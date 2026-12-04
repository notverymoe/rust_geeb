//! Devices and sources: which device and input each raw event comes from,
//! and which devices a player's mapping takes input from.

use std::collections::HashSet;

use glam::DVec2;

use super::bindings::BindingKey;
use crate::backend::{
    BackendEvent, GamepadEvent, GamepadId, GamepadInput, KeyboardEvent, KeyboardInput, MouseEvent, MouseInput,
};

/// A device as the filter sees it: the keyboard and mouse together, or one
/// pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceId {
    KeyboardAndMouse,
    Gamepad(GamepadId),
}

/// One source of input, keyed with its pad's ID so each pad keeps its own
/// state. Its [`BindingKey`] is the same without the ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKey {
    Gamepad(GamepadInput, GamepadId),
    Keyboard(KeyboardInput),
    Mouse(MouseInput),
}

impl SourceKey {
    /// The source and value of an input event, or `None` for an event that
    /// isn't input (focus, connections).
    #[must_use]
    pub const fn from_event(ev: &BackendEvent) -> Option<(Self, f64)> {
        match ev {
            BackendEvent::Gamepad(GamepadEvent::Input { device, source, state }) => {
                Some((Self::Gamepad(*source, *device), *state))
            }
            BackendEvent::Keyboard(KeyboardEvent::Input { source, state }) => Some((Self::Keyboard(*source), *state)),
            BackendEvent::Mouse(MouseEvent::Input { source, state }) => Some((Self::Mouse(*source), *state)),
            _ => None,
        }
    }

    /// Mouse motion's delta, if this is a motion axis, or `None` for any
    /// other source. Motion is summed per tick rather than bound.
    #[must_use]
    pub const fn motion(self, value: f64) -> Option<DVec2> {
        match self {
            Self::Mouse(MouseInput::MoveX) => Some(DVec2::new(value, 0.0)),
            Self::Mouse(MouseInput::MoveY) => Some(DVec2::new(0.0, value)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn device_id(self) -> DeviceId {
        match self {
            Self::Gamepad(_, id) => DeviceId::Gamepad(id),
            _ => DeviceId::KeyboardAndMouse,
        }
    }

    #[must_use]
    pub const fn binding_key(self) -> BindingKey {
        match self {
            Self::Gamepad(i, _) => BindingKey::Gamepad(i),
            Self::Keyboard(i) => BindingKey::Keyboard(i),
            Self::Mouse(i) => BindingKey::Mouse(i),
        }
    }
}

/// The devices a player's mapping takes input from: every device, or only
/// those in a set.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeviceFilter {
    /// `None` takes every device.
    devices: Option<HashSet<DeviceId>>,
}

impl DeviceFilter {
    /// Whether input from `device` passes.
    #[must_use]
    pub fn takes(&self, device: DeviceId) -> bool {
        self.devices.as_ref().is_none_or(|devices| devices.contains(&device))
    }

    /// Takes only the devices in `devices`, or every device if it's `None`.
    pub fn set(&mut self, devices: Option<HashSet<DeviceId>>) {
        self.devices = devices;
    }

    /// Adds `device`. With no set, every device is already taken, so this
    /// does nothing.
    pub fn add(&mut self, device: DeviceId) {
        if let Some(devices) = &mut self.devices {
            devices.insert(device);
        }
    }

    /// Removes `device`, returning whether it was in the set. With no set,
    /// which takes every device, this does nothing and returns `false`.
    pub fn remove(&mut self, device: DeviceId) -> bool {
        self.devices.as_mut().is_some_and(|devices| devices.remove(&device))
    }

    /// Whether every device is taken, with no set.
    #[must_use]
    pub const fn takes_every_device(&self) -> bool {
        self.devices.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: DeviceId = DeviceId::Gamepad(GamepadId::new(0));

    #[test]
    fn empty_set_takes_nothing() {
        let mut filter = DeviceFilter::default();
        filter.set(Some(HashSet::new()));
        assert!(!filter.takes(PAD) && !filter.takes(DeviceId::KeyboardAndMouse));
    }

    #[test]
    fn remove_reports_whether_the_device_was_in_the_set() {
        let mut filter = DeviceFilter::default();
        assert!(!filter.remove(PAD), "no set");

        filter.set(Some(HashSet::from([PAD])));
        assert!(filter.remove(PAD));
        assert!(!filter.remove(PAD), "already gone");
    }

    #[test]
    fn input_events_become_sources_and_others_dont() {
        let pad = BackendEvent::gamepad_input(GamepadInput::LeftStickX, -0.5, GamepadId::new(3));
        assert_eq!(
            SourceKey::from_event(&pad),
            Some((SourceKey::Gamepad(GamepadInput::LeftStickX, GamepadId::new(3)), -0.5))
        );

        let key = BackendEvent::keyboard_input_key(KeyboardInput::KeyW, true);
        assert_eq!(SourceKey::from_event(&key), Some((SourceKey::Keyboard(KeyboardInput::KeyW), 1.0)));

        assert_eq!(SourceKey::from_event(&BackendEvent::Focus(true)), None);
        assert_eq!(SourceKey::from_event(&BackendEvent::gamepad_disconnect(GamepadId::new(0))), None);
    }

    #[test]
    fn only_motion_axes_are_motion() {
        assert_eq!(SourceKey::Mouse(MouseInput::MoveX).motion(3.0), Some(DVec2::new(3.0, 0.0)));
        assert_eq!(SourceKey::Mouse(MouseInput::MoveY).motion(-2.0), Some(DVec2::new(0.0, -2.0)));
        assert_eq!(SourceKey::Mouse(MouseInput::ScrollLinesY).motion(1.0), None);
        assert_eq!(SourceKey::Keyboard(KeyboardInput::KeyW).motion(1.0), None);
    }
}
