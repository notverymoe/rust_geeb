//! The gamepad backend, built on gilrs, for desktop and web.
//!
//! It translates gilrs's events into [`GamepadInput`]s in standard-layout
//! names and does nothing else: no deadzones and no input state of its own.
//! On Android, gilrs has no backend, and [`GilrsBackend::new`] fails with
//! [`GilrsError::NotImplemented`].

use std::collections::{HashMap, VecDeque};

use gilrs::{
    Filter, Gilrs, GilrsBuilder,
    ev::filter::{Jitter, axis_dpad_to_button},
};

pub use gilrs::Error as GilrsError;

use crate::backend::{BackendEvent, GamepadId, GamepadInput, PadModel};

/// Pads through gilrs, polled with [`next_event`](Self::next_event).
///
/// gilrs's default filters are replaced by two applied by hand: the one
/// that turns a hat d-pad into d-pad buttons, and `Jitter`, which drops tiny
/// axis changes. Its deadzone filter is left out, since the mapping stage
/// applies its own radial deadzone. Filtering by hand means gilrs's cached
/// state is updated here, after the filters. Updated before them, the
/// cache would take the raw hat axis, and the d-pad filter, which decides
/// releases from the cached buttons, would never release.
pub struct GilrsBackend {
    /// Whether each pad seen so far is connected, so each connection and
    /// disconnection is reported once.
    connected: HashMap<GamepadId, bool>,

    /// The gilrs context.
    gilrs: Gilrs,

    /// The jitter filter, applied after the d-pad filter.
    jitter: Jitter,

    /// Events to send before polling gilrs: the startup `Connected`s.
    pending: VecDeque<BackendEvent>,
}

impl GilrsBackend {
    /// Creates the gilrs context, and queues a `Connected` for each pad
    /// already plugged in, since gilrs sets those up without one.
    ///
    /// # Errors
    ///
    /// Returns gilrs's error if it can't start: [`GilrsError::NotImplemented`]
    /// where gilrs has no backend for the platform, as on Android, or the
    /// platform's own error, such as udev failing on Linux.
    #[allow(clippy::result_large_err)]
    pub fn new() -> Result<Self, GilrsError> {
        let gilrs = GilrsBuilder::new().with_default_filters(false).set_update_state(false).build()?;

        let mut connected = HashMap::new();
        let mut pending = VecDeque::new();
        for (id, info) in gilrs.gamepads() {
            let Ok(id) = u32::try_from(usize::from(id)) else {
                continue;
            };
            let id = GamepadId::new(id);
            connected.insert(id, true);
            pending.push_back(BackendEvent::gamepad_connect(
                PadModel {
                    name: Some(info.os_name().to_owned()),
                    product: info.product_id(),
                    vendor: info.vendor_id(),
                },
                id,
            ));
        }

        Ok(Self { connected, gilrs, jitter: Jitter::new(), pending })
    }

    /// Returns whether any pad is connected, as of the events returned so
    /// far. Pads already there at startup count from the start.
    #[must_use]
    pub fn has_connected_pad(&self) -> bool {
        self.connected.values().any(|&connected| connected)
    }

    /// Returns the next pad event, or `None` once every event gilrs has
    /// received so far has been returned.
    ///
    /// Call it until it returns `None` once per frame. gilrs's events that
    /// have no raw counterpart, such as button repeats and force feedback,
    /// are skipped, and so are a second `Connected` or `Disconnected` for a
    /// pad already in that state.
    pub fn next_event(&mut self) -> Option<BackendEvent> {
        if let Some(event) = self.pending.pop_front() {
            return Some(event);
        }

        loop {
            let event = self
                .gilrs
                .next_event()
                .filter_ev(&axis_dpad_to_button, &mut self.gilrs)
                .filter_ev(&self.jitter, &mut self.gilrs)?;
            self.gilrs.update(&event);
            let gilrs::Event { id: gid, event, .. } = event;

            let Ok(id) = u32::try_from(usize::from(gid)) else {
                continue;
            };
            let id = GamepadId::new(id);

            let ev = match event {
                gilrs::EventType::Connected => {
                    if !track_connection(&mut self.connected, id, true) {
                        continue;
                    }
                    let info = self.gilrs.gamepad(gid);
                    BackendEvent::gamepad_connect(
                        PadModel {
                            name: Some(info.os_name().to_owned()),
                            product: info.product_id(),
                            vendor: info.vendor_id(),
                        },
                        id,
                    )
                }
                gilrs::EventType::Disconnected => {
                    if !track_connection(&mut self.connected, id, false) {
                        continue;
                    }
                    BackendEvent::gamepad_disconnect(id)
                }

                gilrs::EventType::ButtonPressed(button, _) => {
                    let Some(event) = gilrs_digital_button(id, button, true) else {
                        continue;
                    };
                    event
                }
                gilrs::EventType::ButtonReleased(button, _) => {
                    let Some(event) = gilrs_digital_button(id, button, false) else {
                        continue;
                    };
                    event
                }
                gilrs::EventType::ButtonChanged(button, state, _) => {
                    let Some(event) = gilrs_analog_button(id, button, state as f64) else {
                        continue;
                    };
                    event
                }
                gilrs::EventType::AxisChanged(axis, state, _) => {
                    let Some(event) = gilrs_axis(id, axis, state as f64) else {
                        continue;
                    };
                    event
                }

                // TODO
                gilrs::EventType::ForceFeedbackEffectCompleted => {
                    continue;
                }

                // Ignore
                gilrs::EventType::ButtonRepeated(..) => {
                    continue;
                }
                gilrs::EventType::Dropped => {
                    continue;
                }
                _ => {
                    continue;
                }
            };

            return Some(ev);
        }
    }
}

/// Translates one axis change. Stick axes pass through unchanged.
///
/// `LeftZ` and `RightZ` are where unmapped Xbox-style pads put their
/// triggers, scaled from −1 to 1 like any axis, so they're rescaled to the
/// 0 to 1 of an analog trigger button. On an unmapped pad that puts its
/// right stick there instead, they can't be told apart. Hat d-pad axes have
/// already become buttons, so they're dropped here.
const fn gilrs_axis(id: GamepadId, axis: gilrs::Axis, state: f64) -> Option<BackendEvent> {
    Some(match axis {
        gilrs::Axis::LeftStickX => BackendEvent::gamepad_input(GamepadInput::LeftStickX, state, id),
        gilrs::Axis::LeftStickY => BackendEvent::gamepad_input(GamepadInput::LeftStickY, state, id),
        gilrs::Axis::LeftZ => BackendEvent::gamepad_input(GamepadInput::LeftTrigger, z_axis_to_trigger(state), id),
        gilrs::Axis::RightStickX => BackendEvent::gamepad_input(GamepadInput::RightStickX, state, id),
        gilrs::Axis::RightStickY => BackendEvent::gamepad_input(GamepadInput::RightStickY, state, id),
        gilrs::Axis::RightZ => BackendEvent::gamepad_input(GamepadInput::RightTrigger, z_axis_to_trigger(state), id),
        gilrs::Axis::DPadX => return None,
        gilrs::Axis::DPadY => return None,
        gilrs::Axis::Unknown => return None,
    })
}

/// Records whether a pad is now connected, and returns whether that's a
/// change worth reporting.
///
/// A `Connected` is reported unless the pad is already connected, and a
/// `Disconnected` only if it was connected, so a pad gilrs never reported
/// connected never reports a disconnection.
fn track_connection(connected: &mut HashMap<GamepadId, bool>, id: GamepadId, now: bool) -> bool {
    let was = connected.insert(id, now) == Some(true);
    was != now
}

/// Rescales a `LeftZ` or `RightZ` axis, from −1 at rest to 1 fully pulled,
/// to a trigger's 0 to 1.
const fn z_axis_to_trigger(value: f64) -> f64 {
    value * 0.5 + 0.5
}

/// Translates an analog button's value. Only the triggers are read as
/// analog; every other button is read from its press and release.
const fn gilrs_analog_button(id: GamepadId, btn: gilrs::Button, state: f64) -> Option<BackendEvent> {
    Some(match btn {
        gilrs::Button::LeftTrigger2 => BackendEvent::gamepad_input(GamepadInput::LeftTrigger, state, id),
        gilrs::Button::RightTrigger2 => BackendEvent::gamepad_input(GamepadInput::RightTrigger, state, id),
        _ => return None,
    })
}

/// Translates a button press (`true`) or release (`false`). The triggers
/// are dropped, since their value comes through
/// [`gilrs_analog_button`], and so are unknown buttons.
///
/// gilrs calls the shoulders `LeftTrigger` and `RightTrigger`, and the
/// triggers `LeftTrigger2` and `RightTrigger2`.
const fn gilrs_digital_button(id: GamepadId, btn: gilrs::Button, state: bool) -> Option<BackendEvent> {
    Some(match btn {
        gilrs::Button::South => BackendEvent::gamepad_input_key(GamepadInput::ActionSouth, state, id),
        gilrs::Button::East => BackendEvent::gamepad_input_key(GamepadInput::ActionEast, state, id),
        gilrs::Button::North => BackendEvent::gamepad_input_key(GamepadInput::ActionNorth, state, id),
        gilrs::Button::West => BackendEvent::gamepad_input_key(GamepadInput::ActionWest, state, id),
        gilrs::Button::C => BackendEvent::gamepad_input_key(GamepadInput::ActionC, state, id),
        gilrs::Button::Z => BackendEvent::gamepad_input_key(GamepadInput::ActionZ, state, id),
        gilrs::Button::LeftTrigger => BackendEvent::gamepad_input_key(GamepadInput::LeftShoulder, state, id),
        gilrs::Button::RightTrigger => BackendEvent::gamepad_input_key(GamepadInput::RightShoulder, state, id),
        gilrs::Button::Select => BackendEvent::gamepad_input_key(GamepadInput::Select, state, id),
        gilrs::Button::Start => BackendEvent::gamepad_input_key(GamepadInput::Start, state, id),
        gilrs::Button::Mode => BackendEvent::gamepad_input_key(GamepadInput::Mode, state, id),
        gilrs::Button::LeftThumb => BackendEvent::gamepad_input_key(GamepadInput::LeftThumb, state, id),
        gilrs::Button::RightThumb => BackendEvent::gamepad_input_key(GamepadInput::RightThumb, state, id),
        gilrs::Button::DPadUp => BackendEvent::gamepad_input_key(GamepadInput::DPadUp, state, id),
        gilrs::Button::DPadDown => BackendEvent::gamepad_input_key(GamepadInput::DPadDown, state, id),
        gilrs::Button::DPadLeft => BackendEvent::gamepad_input_key(GamepadInput::DPadLeft, state, id),
        gilrs::Button::DPadRight => BackendEvent::gamepad_input_key(GamepadInput::DPadRight, state, id),

        gilrs::Button::LeftTrigger2 => return None,
        gilrs::Button::RightTrigger2 => return None,
        gilrs::Button::Unknown => return None,
    })
}

#[cfg(test)]
mod tests {
    //! The translation tests use values exact in binary, so their
    //! comparisons are exact.

    use gilrs::{Axis, Button};

    use super::*;
    use crate::backend::GamepadEvent;

    const ID: GamepadId = GamepadId::new(3);

    /// Every button gilrs reads by press and release, with the input it
    /// should become.
    const DIGITAL: [(Button, GamepadInput); 17] = [
        (Button::South, GamepadInput::ActionSouth),
        (Button::East, GamepadInput::ActionEast),
        (Button::North, GamepadInput::ActionNorth),
        (Button::West, GamepadInput::ActionWest),
        (Button::C, GamepadInput::ActionC),
        (Button::Z, GamepadInput::ActionZ),
        (Button::LeftTrigger, GamepadInput::LeftShoulder),
        (Button::RightTrigger, GamepadInput::RightShoulder),
        (Button::Select, GamepadInput::Select),
        (Button::Start, GamepadInput::Start),
        (Button::Mode, GamepadInput::Mode),
        (Button::LeftThumb, GamepadInput::LeftThumb),
        (Button::RightThumb, GamepadInput::RightThumb),
        (Button::DPadUp, GamepadInput::DPadUp),
        (Button::DPadDown, GamepadInput::DPadDown),
        (Button::DPadLeft, GamepadInput::DPadLeft),
        (Button::DPadRight, GamepadInput::DPadRight),
    ];

    /// Every stick axis, with the input it should become.
    const STICKS: [(Axis, GamepadInput); 4] = [
        (Axis::LeftStickX, GamepadInput::LeftStickX),
        (Axis::LeftStickY, GamepadInput::LeftStickY),
        (Axis::RightStickX, GamepadInput::RightStickX),
        (Axis::RightStickY, GamepadInput::RightStickY),
    ];

    /// Unpacks a translated pad input for comparison, since the raw event
    /// types don't implement `PartialEq`. Panics on any other event.
    fn unpack(event: Option<BackendEvent>) -> Option<(GamepadId, GamepadInput, f64)> {
        match event? {
            BackendEvent::Gamepad(GamepadEvent::Input { device, source, state }) => Some((device, source, state)),
            other => panic!("not a pad input: {other:?}"),
        }
    }

    #[test]
    fn digital_buttons_keep_their_names_and_state() {
        for (button, input) in DIGITAL {
            assert_eq!(unpack(gilrs_digital_button(ID, button, true)), Some((ID, input, 1.0)), "{button:?} pressed");
            assert_eq!(unpack(gilrs_digital_button(ID, button, false)), Some((ID, input, 0.0)), "{button:?} released");
        }
    }

    #[test]
    fn triggers_and_unknown_buttons_are_not_digital() {
        for button in [Button::LeftTrigger2, Button::RightTrigger2, Button::Unknown] {
            assert!(gilrs_digital_button(ID, button, true).is_none(), "{button:?}");
        }
    }

    #[test]
    fn only_triggers_are_analog() {
        assert_eq!(
            unpack(gilrs_analog_button(ID, Button::LeftTrigger2, 0.25)),
            Some((ID, GamepadInput::LeftTrigger, 0.25))
        );
        assert_eq!(
            unpack(gilrs_analog_button(ID, Button::RightTrigger2, 1.0)),
            Some((ID, GamepadInput::RightTrigger, 1.0))
        );

        for (button, _) in DIGITAL {
            assert!(gilrs_analog_button(ID, button, 0.5).is_none(), "{button:?}");
        }
        assert!(gilrs_analog_button(ID, Button::Unknown, 0.5).is_none());
    }

    #[test]
    fn stick_axes_pass_through() {
        for (axis, input) in STICKS {
            for value in [-1.0, -0.25, 0.0, 0.75] {
                assert_eq!(unpack(gilrs_axis(ID, axis, value)), Some((ID, input, value)), "{axis:?} at {value}");
            }
        }
    }

    #[test]
    fn z_axes_become_triggers() {
        assert_eq!(unpack(gilrs_axis(ID, Axis::LeftZ, -1.0)), Some((ID, GamepadInput::LeftTrigger, 0.0)));
        assert_eq!(unpack(gilrs_axis(ID, Axis::RightZ, 1.0)), Some((ID, GamepadInput::RightTrigger, 1.0)));
    }

    #[test]
    fn hat_and_unknown_axes_are_dropped() {
        for axis in [Axis::DPadX, Axis::DPadY, Axis::Unknown] {
            assert!(gilrs_axis(ID, axis, 1.0).is_none(), "{axis:?}");
        }
    }

    #[test]
    fn z_axis_rests_at_zero_and_pulls_to_one() {
        assert_eq!(z_axis_to_trigger(-1.0), 0.0);
        assert_eq!(z_axis_to_trigger(0.0), 0.5);
        assert_eq!(z_axis_to_trigger(1.0), 1.0);
    }

    #[test]
    fn each_connection_and_disconnection_is_reported_once() {
        let mut connected = HashMap::new();
        let pad = GamepadId::new(0);

        assert!(track_connection(&mut connected, pad, true), "first connection");
        assert!(!track_connection(&mut connected, pad, true), "repeated connection");
        assert!(track_connection(&mut connected, pad, false), "disconnection");
        assert!(!track_connection(&mut connected, pad, false), "repeated disconnection");
        assert!(track_connection(&mut connected, pad, true), "reconnection");
    }

    #[test]
    fn unknown_pad_disconnecting_is_not_reported() {
        let mut connected = HashMap::new();
        assert!(track_connection(&mut connected, GamepadId::new(0), true));

        assert!(!track_connection(&mut connected, GamepadId::new(1), false), "never connected");
        assert!(!track_connection(&mut connected, GamepadId::new(0), true), "other pads unaffected");
    }
}
