//! The controller snapshot carts read each tick.
//!
//! Every device a player holds feeds one [`Controller`]: a fixed core of
//! buttons, sticks and triggers, plus a right analog whose mode the cart
//! requests ([`Modular`]).

use glam::Vec2;

mod construct;
mod input;

pub(crate) use input::ControllerInput;

/// One player's controller, as of one tick.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Controller {
    /// The d-pad.
    pub dir: Pad,
    /// The four face buttons, by compass direction.
    pub face: Pad,

    /// The menu button.
    pub menu: Digital,
    /// The pause button.
    pub pause: Digital,

    /// The left stick's click.
    pub l_click: Digital,
    /// The right stick's click.
    pub r_click: Digital,

    /// The left stick.
    pub l_analog: Axis2,
    /// The right analog, in the mode the cart requested.
    pub r_analog: Modular,

    /// The left shoulder button.
    pub l_shoulder: Digital,
    /// The right shoulder button.
    pub r_shoulder: Digital,

    /// The left trigger.
    pub l_trigger: Axis,
    /// The right trigger.
    pub r_trigger: Axis,
}

/// A digital control: whether it's held, and its edges since the previous
/// tick.
///
/// The counts saturate, so a tap that starts and ends between two ticks
/// still reads as one press and one release. With several sources on one
/// control, it's down while any source holds it, and pressing a second
/// source while the first is held isn't a second press.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Digital {
    /// Whether it's held now.
    pub down: bool,
    /// Presses since the previous tick.
    pub presses: u16,
    /// Releases since the previous tick.
    pub releases: u16,
}

/// Four digital controls by compass direction: the d-pad, the face
/// buttons, or a stick's directions.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Pad {
    /// Up, or the top face button.
    pub north: Digital,
    /// Right, or the right face button.
    pub east: Digital,
    /// Left, or the left face button.
    pub west: Digital,
    /// Down, or the bottom face button.
    pub south: Digital,
}

/// An analog trigger: its value, and a digital state with hysteresis
/// between its press and release thresholds.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Axis {
    /// From 0 at rest to 1 fully pulled.
    pub value: f32,
    /// Down past the press threshold, and up again below the lower release
    /// threshold.
    pub state: Digital,
}

/// A stick: its position, and the directions it's pushed in.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Axis2 {
    /// The position after deadzones, each axis from −1 to 1.
    pub value: Vec2,
    /// The directions, each half of an axis bound like a button: pressed
    /// past 0.5 and released below 0.4, before the deadzone. A diagonal
    /// holds both of its directions.
    pub state: Pad,
}

/// The right analog's modes, as a cart requests them.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum ModularMode {
    /// Look deltas from the mouse and right stick.
    #[default]
    Tilt,
    /// A virtual cursor moved by the mouse and right stick.
    Cursor,
    /// The right stick as a position.
    Stick,
}

/// The right analog's reading, in the mode the cart requested.
///
/// A mode with nothing behind it reads as unchanged: zero for `Tilt` and
/// `Stick`, and the last position for `Cursor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Modular {
    /// The rotation since the previous tick, in radians, to add to the
    /// camera's yaw and pitch without multiplying by `dt`: positive x turns
    /// left, and positive y looks up.
    Tilt(Vec2),
    /// The cursor's position, in framebuffer pixels and in NDC.
    Cursor(Cursor),
    /// The right stick, like the left.
    Stick(Axis2),
}

impl Default for Modular {
    fn default() -> Self {
        Self::Tilt(Vec2::ZERO)
    }
}

impl Modular {
    /// Returns the look delta, if the mode is `Tilt`.
    #[must_use]
    pub const fn tilt(self) -> Option<Vec2> {
        match self {
            Modular::Tilt(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the cursor's position, if the mode is `Cursor`.
    #[must_use]
    pub const fn cursor(self) -> Option<Cursor> {
        match self {
            Modular::Cursor(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the stick, if the mode is `Stick`.
    #[must_use]
    pub const fn stick(self) -> Option<Axis2> {
        match self {
            Modular::Stick(value) => Some(value),
            _ => None,
        }
    }
}

/// The virtual cursor's position, in two forms.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Cursor {
    /// In framebuffer pixels, continuous, with the origin at the top-left
    /// and y down. Always inside the framebuffer, so flooring it gives a
    /// real pixel.
    pub pixels: Vec2,
    /// In NDC, from −1 to 1 with y up, ready to unproject.
    pub ndc: Vec2,
}

#[cfg(test)]
mod tests {
    //! Tests for the controller's public types.

    use super::*;

    #[test]
    fn modular_accessors_answer_only_their_own_mode() {
        let delta = Vec2::new(0.5, -0.25);
        let stick = Axis2 { value: delta, state: Pad::default() };

        let tilt = Modular::Tilt(delta);
        assert_eq!((tilt.tilt(), tilt.cursor(), tilt.stick()), (Some(delta), None, None));

        let position = Cursor { pixels: Vec2::new(160.0, 120.0), ndc: Vec2::ZERO };
        let cursor = Modular::Cursor(position);
        assert_eq!((cursor.tilt(), cursor.cursor(), cursor.stick()), (None, Some(position), None));

        let stick_mode = Modular::Stick(stick);
        assert_eq!((stick_mode.tilt(), stick_mode.cursor(), stick_mode.stick()), (None, None, Some(stick)));
    }

    #[test]
    fn blank_controller_reads_tilt_at_rest() {
        assert_eq!(Controller::default().r_analog.tilt(), Some(Vec2::ZERO));
    }
}
