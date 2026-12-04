//! GEEB's default layout: which raw inputs feed which controller inputs
//! when the cart doesn't replace them.
//!
//! The keyboard is one-handed and the same with or without a mouse. Pads use
//! their standard-layout names, so each pad button feeds the controller
//! input of the same name.
//!
//! Each stick axis is one binding feeding two of the stick's directions: the
//! side above zero and the side below it. gilrs reports up as positive y on
//! every platform. A key feeds one direction, as a button does, so A and a
//! stick pushed left both hold the left stick's west.

use crate::backend::{GamepadInput as Pad, KeyboardInput as Key, MouseInput as Mouse};
use crate::controller::ControllerInput as C;

use super::bindings::{Binding as B, BindingKey as K};

/// The default layout, as source and binding pairs, each source once.
pub const DEFAULT: &[(K, B)] = &[
    // The pad's face buttons, by position.
    (K::Gamepad(Pad::ActionSouth), B::button(C::FaceSouth)),
    (K::Gamepad(Pad::ActionEast), B::button(C::FaceEast)),
    (K::Gamepad(Pad::ActionWest), B::button(C::FaceWest)),
    (K::Gamepad(Pad::ActionNorth), B::button(C::FaceNorth)),
    // The pad's d-pad.
    (K::Gamepad(Pad::DPadUp), B::button(C::DirNorth)),
    (K::Gamepad(Pad::DPadRight), B::button(C::DirEast)),
    (K::Gamepad(Pad::DPadDown), B::button(C::DirSouth)),
    (K::Gamepad(Pad::DPadLeft), B::button(C::DirWest)),
    // The pad's centre buttons. The guide button is left to the OS or Steam.
    (K::Gamepad(Pad::Select), B::button(C::Menu)),
    (K::Gamepad(Pad::Start), B::button(C::Pause)),
    // The pad's shoulders, triggers and stick clicks.
    (K::Gamepad(Pad::LeftShoulder), B::button(C::LShoulder)),
    (K::Gamepad(Pad::RightShoulder), B::button(C::RShoulder)),
    (K::Gamepad(Pad::LeftTrigger), B::trigger(C::LTrigger)),
    (K::Gamepad(Pad::RightTrigger), B::trigger(C::RTrigger)),
    (K::Gamepad(Pad::LeftThumb), B::button(C::LClick)),
    (K::Gamepad(Pad::RightThumb), B::button(C::RClick)),
    // The pad's sticks, each axis feeding the direction on either side.
    (K::Gamepad(Pad::LeftStickX), B::axis(C::LAnalogStickEast, C::LAnalogStickWest)),
    (K::Gamepad(Pad::LeftStickY), B::axis(C::LAnalogStickNorth, C::LAnalogStickSouth)),
    (K::Gamepad(Pad::RightStickX), B::axis(C::RAnalogStickEast, C::RAnalogStickWest)),
    (K::Gamepad(Pad::RightStickY), B::axis(C::RAnalogStickNorth, C::RAnalogStickSouth)),
    // The left stick on WASD, a key for each direction, and its click on
    // Left Shift.
    (K::Keyboard(Key::KeyW), B::button(C::LAnalogStickNorth)),
    (K::Keyboard(Key::KeyD), B::button(C::LAnalogStickEast)),
    (K::Keyboard(Key::KeyS), B::button(C::LAnalogStickSouth)),
    (K::Keyboard(Key::KeyA), B::button(C::LAnalogStickWest)),
    (K::Keyboard(Key::ShiftLeft), B::button(C::LClick)),
    // The face buttons: Space, C, R and F for south, east, west and north.
    (K::Keyboard(Key::Space), B::button(C::FaceSouth)),
    (K::Keyboard(Key::KeyC), B::button(C::FaceEast)),
    (K::Keyboard(Key::KeyR), B::button(C::FaceWest)),
    (K::Keyboard(Key::KeyF), B::button(C::FaceNorth)),
    // The d-pad on 1 to 4, clockwise from north.
    (K::Keyboard(Key::Digit1), B::button(C::DirNorth)),
    (K::Keyboard(Key::Digit2), B::button(C::DirEast)),
    (K::Keyboard(Key::Digit3), B::button(C::DirSouth)),
    (K::Keyboard(Key::Digit4), B::button(C::DirWest)),
    // Shoulders, triggers, select, start and the right stick's click.
    (K::Keyboard(Key::KeyQ), B::button(C::LShoulder)),
    (K::Keyboard(Key::KeyE), B::button(C::RShoulder)),
    (K::Keyboard(Key::KeyZ), B::trigger(C::LTrigger)),
    (K::Keyboard(Key::KeyX), B::trigger(C::RTrigger)),
    (K::Keyboard(Key::Tab), B::button(C::Menu)),
    (K::Keyboard(Key::Backquote), B::button(C::Pause)),
    (K::Keyboard(Key::KeyV), B::button(C::RClick)),
    // The mouse's buttons: left fires, so it's the right trigger.
    (K::Mouse(Mouse::Left), B::trigger(C::RTrigger)),
    (K::Mouse(Mouse::Right), B::trigger(C::LTrigger)),
    (K::Mouse(Mouse::Middle), B::button(C::RClick)),
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn each_source_is_bound_once() {
        let mut seen = HashSet::new();
        for (source, _) in DEFAULT {
            assert!(seen.insert(*source), "{source:?} is bound twice");
        }
    }

    /// Every target a binding in `DEFAULT` feeds from sources `keep` accepts.
    fn targets_fed_by(keep: impl Fn(&K) -> bool) -> HashSet<C> {
        DEFAULT
            .iter()
            .filter(|(source, _)| keep(source))
            .flat_map(|(_, binding)| [Some(binding.above), binding.below])
            .flatten()
            .map(|target| target.input)
            .collect()
    }

    #[test]
    fn a_pad_feeds_every_target() {
        let fed = targets_fed_by(|source| matches!(source, K::Gamepad(_)));
        assert_eq!(fed.len(), C::SIZE);
    }

    #[test]
    fn keyboard_and_mouse_feed_everything_but_the_right_stick() {
        let fed = targets_fed_by(|source| !matches!(source, K::Gamepad(_)));
        let right_stick = [C::RAnalogStickNorth, C::RAnalogStickEast, C::RAnalogStickSouth, C::RAnalogStickWest];
        for target in C::ALL {
            assert_eq!(fed.contains(&target), !right_stick.contains(&target), "{target:?}");
        }
    }
}
