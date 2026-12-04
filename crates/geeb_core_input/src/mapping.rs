//! The mapping stage: which raw inputs feed which controller inputs, and
//! the state built from them.
//!
//! [`PlayerMapping`] is one player's mapping, and coordinates its parts:
//! - [`bindings`]: which raw input feeds which targets, and at what
//!   thresholds, with GEEB's default layout in [`layout`];
//! - [`device`]: which device and source each event comes from, and the
//!   filter on which devices the player takes input from;
//! - [`tracker`]: event-time state, with each source's state, each target's
//!   holders and edges, and mouse motion;
//! - [`integrator`]: tick-time integration into a [`Controller`], with the
//!   [`settings`] it applies.
//!
//! Rules that span parts live here: focus, and releasing a device that
//! disconnects or leaves the filter.

use std::{collections::HashSet, time::Duration};

use glam::DVec2;

use crate::{
    Controller,
    backend::{BackendEvent, GamepadEvent},
    controller::ModularMode,
};

pub(crate) mod bindings;
mod device;
mod integrator;
mod layout;
mod per_input;
mod settings;
mod tracker;

use bindings::Bindings;
pub use device::DeviceId;
use device::{DeviceFilter, SourceKey};
use integrator::Integrator;
use settings::Settings;
use tracker::Tracker;

#[cfg(test)]
mod tests;

/// One player's mapping, from raw events to each tick's [`Controller`].
#[derive(Debug)]
pub struct PlayerMapping {
    has_focus: bool,
    bindings: Bindings,
    filter: DeviceFilter,
    tracker: Tracker,
    integrator: Integrator,
    controller: Controller,
}

impl PlayerMapping {
    /// A mapping on GEEB's default layout and settings, with nothing held,
    /// taking input from every device.
    ///
    /// It starts unfocused, so input is dropped until the manager sets focus,
    /// once the window is focused and the pointer grabbed.
    #[must_use]
    pub fn with_default_layout() -> Self {
        Self {
            has_focus: false,
            bindings: layout::DEFAULT.iter().copied().collect(),
            filter: DeviceFilter::default(),
            tracker: Tracker::default(),
            integrator: Integrator::new(Settings::DEFAULT),
            controller: Controller::default(),
        }
    }

    /// Builds this tick's [`Controller`].
    pub fn integrate(&mut self, dt: Duration, framebuffer: DVec2) {
        self.controller = self.integrator.integrate(&mut self.tracker, dt, framebuffer);
    }

    pub const fn controller(&self) -> &Controller {
        &self.controller
    }

    /// Requests the right analog's mode, from the next snapshot. Every
    /// request centres Cursor, even while already in Cursor, so request it
    /// once rather than every tick.
    pub const fn request_mode(&mut self, mode: ModularMode) {
        self.integrator.request_mode(mode);
    }

    pub fn on_event(&mut self, ev: &BackendEvent) {
        match ev {
            BackendEvent::Gamepad(GamepadEvent::Disconnected(id)) => self.remove_device(DeviceId::Gamepad(*id)),
            ev => {
                if self.has_focus {
                    let Some((source, value)) = SourceKey::from_event(ev) else { return };
                    // Filter input devices, if filter is set.
                    if !self.filter.takes(source.device_id()) {
                        return;
                    }
                    if let Some(delta) = source.motion(value) {
                        self.tracker.add_motion(delta);
                    } else if let Some(binding) = self.bindings.get(&source.binding_key()) {
                        self.tracker.update(source, *binding, value);
                    }
                }
            }
        }
    }

    /// Takes input only from the devices in `filter`, or from every device
    /// if it's `None`.
    ///
    /// Each device that no longer passes has everything it held released,
    /// with edges, as [`remove_device`](Self::remove_device) does.
    pub fn set_filter(&mut self, filter: Option<HashSet<DeviceId>>) {
        self.filter.set(filter);
        let leaving: HashSet<DeviceId> = self.tracker.devices().filter(|&device| !self.filter.takes(device)).collect();
        for device in leaving {
            self.remove_device(device);
        }
    }

    /// Adds `device` to the filter. With no filter, every device is already
    /// taken, so this does nothing.
    pub fn add_to_filter(&mut self, device: DeviceId) {
        self.filter.add(device);
    }

    /// Removes `device` from the filter, releasing everything it held, with
    /// edges. With no filter, which takes every device, this does nothing:
    /// set a filter first with [`set_filter`](Self::set_filter).
    pub fn remove_from_filter(&mut self, device: DeviceId) {
        if self.filter.remove(device) {
            self.remove_device(device);
        }
    }

    /// Releases everything `device` holds, with edges, and forgets its
    /// state, as when a pad disconnects. Its next input starts from rest.
    pub fn remove_device(&mut self, device: DeviceId) {
        self.tracker.remove_device(device);
    }

    pub(crate) fn set_focus(&mut self, has_focus: bool) {
        if has_focus == self.has_focus {
            return;
        }

        if !has_focus {
            self.tracker.release_all();
        }

        self.has_focus = has_focus;
    }
}
