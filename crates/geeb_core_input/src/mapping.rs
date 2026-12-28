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
        self.tracker.remove_devices(|device| !self.filter.takes(device));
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

#[cfg(test)]
mod tests {
    //! Tests for [`PlayerMapping`]: the rules that span its parts, through
    //! raw events on the default layout. Focus, disconnects, the device filter
    //! and motion's routing are here; each part's own behaviour is tested
    //! beside it. Focus is set directly, as the manager sets it from the
    //! window's focus and the grab.
    //!
    //! Space and each pad's south button both feed the face's south, so they
    //! stand in for a key and a pad holding the same target.

    use super::*;
    use crate::{
        Digital, Modular,
        backend::{GamepadId, GamepadInput, KeyboardInput, MouseInput},
        controller::ControllerInput,
    };

    /// A controller state on the default layout, focused.
    fn focused() -> PlayerMapping {
        let mut state = PlayerMapping::with_default_layout();
        state.set_focus(true);
        state
    }

    /// A focused controller state taking input only from `devices`.
    fn filtered_to(devices: &[DeviceId]) -> PlayerMapping {
        let mut state = focused();
        state.set_filter(Some(devices.iter().copied().collect()));
        state
    }

    /// The face's south: holders, presses and releases.
    fn south_counts(state: &PlayerMapping) -> (u64, u64, u64) {
        state.tracker.counts(ControllerInput::FaceSouth)
    }

    /// Space pressed (`true`) or released (`false`).
    const fn space(down: bool) -> BackendEvent {
        BackendEvent::keyboard_input_key(KeyboardInput::Space, down)
    }

    /// Pad `id`'s south button pressed (`true`) or released (`false`).
    const fn south(down: bool, id: u32) -> BackendEvent {
        BackendEvent::gamepad_input_key(GamepadInput::ActionSouth, down, GamepadId::new(id))
    }

    /// Pad `id`'s left stick's x at `value`.
    const fn stick_x(value: f64, id: u32) -> BackendEvent {
        BackendEvent::gamepad_input(GamepadInput::LeftStickX, value, GamepadId::new(id))
    }

    const fn disconnect(id: u32) -> BackendEvent {
        BackendEvent::gamepad_disconnect(GamepadId::new(id))
    }

    /// Mouse motion of `x` then `y`, as backends send it.
    fn move_mouse(state: &mut PlayerMapping, x: f64, y: f64) {
        state.on_event(&BackendEvent::mouse_input(MouseInput::MoveX, x));
        state.on_event(&BackendEvent::mouse_input(MouseInput::MoveY, y));
    }

    const PAD_0: DeviceId = DeviceId::Gamepad(GamepadId::new(0));

    // Routing.

    #[test]
    fn starts_unfocused_until_told_otherwise() {
        let mut state = PlayerMapping::with_default_layout();
        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (0, 0, 0), "dropped before the first focus");

        state.set_focus(true);
        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (1, 1, 0));
    }

    #[test]
    fn unbound_input_is_ignored() {
        let mut state = focused();
        state.on_event(&BackendEvent::keyboard_input_key(KeyboardInput::KeyP, true));
        state.on_event(&BackendEvent::gamepad_input_key(GamepadInput::ActionC, true, GamepadId::new(0)));
        assert_eq!(state.tracker.tracked(), 0, "nothing is tracked for an unbound input");
        for input in ControllerInput::ALL {
            assert_eq!(state.tracker.counts(input), (0, 0, 0), "{input:?}");
        }
    }

    #[test]
    fn mouse_buttons_go_through_their_binding() {
        let mut state = focused();
        state.on_event(&BackendEvent::mouse_input_key(MouseInput::Left, true));
        assert_eq!(state.tracker.counts(ControllerInput::RTrigger), (1, 1, 0));
        state.on_event(&BackendEvent::mouse_input_key(MouseInput::Left, false));
        assert_eq!(state.tracker.counts(ControllerInput::RTrigger), (0, 1, 1));
    }

    #[test]
    fn motion_is_summed_and_never_bound() {
        let mut state = focused();
        move_mouse(&mut state, 3.0, -1.0);
        move_mouse(&mut state, -5.0, 4.0);
        assert_eq!(state.tracker.motion(), DVec2::new(-2.0, 3.0));
        assert_eq!(state.tracker.tracked(), 0, "motion keeps no source state");
    }

    #[test]
    fn integrate_builds_the_snapshot_in_the_requested_mode() {
        let mut state = focused();
        state.on_event(&space(true));
        state.request_mode(ModularMode::Tilt);
        state.integrate(Duration::from_millis(16), DVec2::new(320.0, 240.0));
        assert_eq!(state.controller.face.south, Digital { down: true, presses: 1, releases: 0 });
        assert!(matches!(state.controller.r_analog, Modular::Tilt(_)));
    }

    // Focus.

    #[test]
    fn focus_loss_releases_each_held_target_once() {
        let mut state = focused();
        state.on_event(&space(true));
        state.on_event(&south(true, 0));

        state.set_focus(false);
        assert_eq!(south_counts(&state), (0, 1, 1));
        assert_eq!(state.tracker.tracked(), 0, "every device's state is forgotten");

        state.set_focus(false);
        assert_eq!(south_counts(&state), (0, 1, 1), "a second loss changes nothing");
    }

    #[test]
    fn a_raw_focus_event_changes_nothing() {
        let mut state = focused();
        state.on_event(&space(true));
        state.on_event(&BackendEvent::Focus(false));
        assert_eq!(south_counts(&state), (1, 1, 0), "focus is the manager's to set");
    }

    #[test]
    fn input_while_unfocused_is_ignored_along_with_its_release() {
        let mut state = focused();
        state.set_focus(false);

        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (0, 0, 0), "pressed while unfocused");
        assert_eq!(state.tracker.tracked(), 0, "nothing is tracked while unfocused");

        state.set_focus(true);
        assert_eq!(south_counts(&state), (0, 0, 0), "still held, but not pressed on return");

        state.on_event(&space(false));
        assert_eq!(south_counts(&state), (0, 0, 0), "its release counts nothing");

        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (1, 1, 0), "pressed again after the return");
    }

    #[test]
    fn motion_while_unfocused_is_ignored() {
        let mut state = focused();
        state.set_focus(false);
        move_mouse(&mut state, 30.0, 10.0);
        state.set_focus(true);
        assert_eq!(state.tracker.motion(), DVec2::ZERO);
    }

    // Disconnects.

    #[test]
    fn disconnect_releases_everything_the_pad_held() {
        let mut state = focused();
        state.on_event(&south(true, 0));
        state.on_event(&stick_x(-1.0, 0));

        state.on_event(&disconnect(0));
        assert_eq!(south_counts(&state), (0, 1, 1), "the button");
        assert_eq!(state.tracker.counts(ControllerInput::LAnalogStickWest), (0, 1, 1), "the stick's held side");
        assert_eq!(state.tracker.counts(ControllerInput::LAnalogStickEast), (0, 0, 0), "the stick's other side");
        assert_eq!(state.tracker.tracked(), 0, "the pad's state is forgotten");
    }

    #[test]
    fn disconnect_after_focus_loss_releases_nothing_twice() {
        let mut state = focused();
        state.on_event(&south(true, 0));
        state.set_focus(false);
        state.on_event(&disconnect(0));
        assert_eq!(south_counts(&state), (0, 1, 1), "released once, by the focus loss");
    }

    #[test]
    fn disconnect_while_unfocused_leaves_the_return_clean() {
        let mut state = focused();
        state.set_focus(false);
        state.on_event(&south(true, 0));
        state.on_event(&disconnect(0));
        state.set_focus(true);

        state.on_event(&south(true, 0));
        assert_eq!(south_counts(&state), (1, 1, 0), "the first press after the return");
    }

    // The device filter.

    #[test]
    fn filter_takes_only_its_pads() {
        let mut state = filtered_to(&[PAD_0]);
        state.on_event(&south(true, 1));
        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (0, 0, 0), "another pad and the keyboard");
        assert_eq!(state.tracker.tracked(), 0, "nothing is tracked for a filtered device");

        state.on_event(&south(true, 0));
        assert_eq!(south_counts(&state), (1, 1, 0), "its own pad");
    }

    #[test]
    fn filter_on_keyboard_and_mouse_takes_both_and_no_pads() {
        let mut state = filtered_to(&[DeviceId::KeyboardAndMouse]);
        state.on_event(&south(true, 0));
        assert_eq!(south_counts(&state), (0, 0, 0), "a pad");

        state.on_event(&space(true));
        state.on_event(&BackendEvent::mouse_input_key(MouseInput::Left, true));
        assert_eq!(south_counts(&state), (1, 1, 0), "the keyboard");
        assert_eq!(state.tracker.counts(ControllerInput::RTrigger), (1, 1, 0), "the mouse");
    }

    #[test]
    fn setting_a_filter_releases_the_devices_leaving_it() {
        let mut state = focused();
        state.on_event(&south(true, 0));
        state.on_event(&stick_x(1.0, 1));

        state.set_filter(Some(HashSet::from([PAD_0])));
        assert_eq!(south_counts(&state), (1, 1, 0), "pad 0 stays");
        assert_eq!(state.tracker.counts(ControllerInput::LAnalogStickEast), (0, 1, 1), "pad 1 leaves");

        state.on_event(&stick_x(-1.0, 1));
        assert_eq!(
            state.tracker.counts(ControllerInput::LAnalogStickWest),
            (0, 0, 0),
            "pad 1 is filtered from then on"
        );
    }

    #[test]
    fn setting_a_filter_drops_the_mouses_motion() {
        let mut state = focused();
        move_mouse(&mut state, 30.0, 0.0);
        state.set_filter(Some(HashSet::from([PAD_0])));
        assert_eq!(state.tracker.motion(), DVec2::ZERO, "though it held nothing");
    }

    #[test]
    fn devices_leaving_with_opposite_directions_tap_neither() {
        let mut state = focused();
        state.on_event(&stick_x(-1.0, 0));
        state.on_event(&stick_x(1.0, 1));
        // The west was let go when the east cancelled it.
        state.set_filter(Some(HashSet::new()));
        assert_eq!(state.tracker.counts(ControllerInput::LAnalogStickWest), (0, 1, 1));
        assert_eq!(state.tracker.counts(ControllerInput::LAnalogStickEast), (0, 0, 0));
    }

    #[test]
    fn a_pad_unplugged_with_opposite_directions_held_taps_neither() {
        let mut state = focused();
        for input in [GamepadInput::DPadLeft, GamepadInput::DPadRight] {
            state.on_event(&BackendEvent::gamepad_input_key(input, true, GamepadId::new(0)));
        }
        state.on_event(&disconnect(0));
        assert_eq!(state.tracker.counts(ControllerInput::DirWest), (0, 1, 1));
        assert_eq!(state.tracker.counts(ControllerInput::DirEast), (0, 0, 0));
    }

    #[test]
    fn clearing_the_filter_releases_nothing() {
        let mut state = filtered_to(&[PAD_0]);
        state.on_event(&south(true, 0));
        state.set_filter(None);
        assert_eq!(south_counts(&state), (1, 1, 0));

        state.on_event(&space(true));
        assert_eq!(south_counts(&state), (2, 1, 0), "the keyboard is taken again");
    }

    #[test]
    fn removing_from_the_filter_releases_and_adding_back_starts_from_rest() {
        let mut state = filtered_to(&[PAD_0]);
        state.on_event(&south(true, 0));

        state.remove_from_filter(PAD_0);
        assert_eq!(south_counts(&state), (0, 1, 1));

        state.add_to_filter(PAD_0);
        state.on_event(&south(false, 0));
        assert_eq!(south_counts(&state), (0, 1, 1), "a release from before counts nothing");
        state.on_event(&south(true, 0));
        assert_eq!(south_counts(&state), (1, 2, 1));
    }

    #[test]
    fn filter_changes_without_a_filter_do_nothing() {
        let mut state = focused();
        state.on_event(&south(true, 0));

        state.remove_from_filter(PAD_0);
        assert_eq!(south_counts(&state), (1, 1, 0), "every device is still taken");
        state.add_to_filter(PAD_0);
        assert!(state.filter.takes_every_device(), "adding doesn't start a filter");
    }

    #[test]
    fn motion_is_filtered_with_keyboard_and_mouse() {
        let mut state = filtered_to(&[PAD_0]);
        move_mouse(&mut state, 3.0, -1.0);
        assert_eq!(state.tracker.motion(), DVec2::ZERO, "a player on a pad only");

        state.set_filter(Some(HashSet::from([DeviceId::KeyboardAndMouse])));
        move_mouse(&mut state, 3.0, -1.0);
        assert_eq!(state.tracker.motion(), DVec2::new(3.0, -1.0), "a player on keyboard and mouse");
    }
}
