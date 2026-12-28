//! Raw input events, as backends emit them.
//!
//! Every backend (gilrs for pads, `geeb` for the window's keyboard, mouse
//! and focus) translates its device events into [`BackendEvent`]s and
//! does nothing else: no bindings, deadzones or state. Events are tagged by
//! source, so the mapping stage can combine sources on one control.
//!
//! Every input carries one `f64`: 1 for a press and 0 for a release, a
//! trigger's pull or one axis of a stick, or a delta for scrolling and
//! motion. Two-dimensional inputs arrive as one event per axis, x first.

/// One raw input event from any backend.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum BackendEvent {
    /// A pad event, tagged with the pad's ID.
    Gamepad(GamepadEvent),

    /// A physical key pressed or released.
    Keyboard(KeyboardEvent),

    /// A mouse button, scroll, motion or grab event.
    Mouse(MouseEvent),

    /// The window gained (`true`) or lost (`false`) focus.
    ///
    /// Keys and buttons released while unfocused send no release, so
    /// anything held when focus is lost has to be treated as released.
    /// Pads keep reporting while unfocused, and so can raw mouse motion on
    /// Wayland.
    Focus(bool),
}

impl BackendEvent {
    /// A pad connecting.
    #[must_use]
    pub const fn gamepad_connect(model: PadModel, device: GamepadId) -> Self {
        Self::Gamepad(GamepadEvent::Connected(device, model))
    }

    /// A pad disconnecting.
    #[must_use]
    pub const fn gamepad_disconnect(device: GamepadId) -> Self {
        Self::Gamepad(GamepadEvent::Disconnected(device))
    }

    /// A pad input's new value.
    #[must_use]
    pub const fn gamepad_input(source: GamepadInput, state: f64, device: GamepadId) -> Self {
        Self::Gamepad(GamepadEvent::Input { device, source, state })
    }

    /// A pad button pressed (`true`) or released (`false`), as 1 or 0.
    #[must_use]
    pub const fn gamepad_input_key(source: GamepadInput, state: bool, device: GamepadId) -> Self {
        Self::gamepad_input(source, state as u64 as f64, device)
    }

    /// A mouse input's new value or delta.
    #[must_use]
    pub const fn mouse_input(source: MouseInput, state: f64) -> Self {
        Self::Mouse(MouseEvent::Input { source, state })
    }

    /// A mouse button pressed (`true`) or released (`false`), as 1 or 0.
    #[must_use]
    pub const fn mouse_input_key(source: MouseInput, state: bool) -> Self {
        Self::mouse_input(source, state as u64 as f64)
    }

    /// A key's new value.
    #[must_use]
    pub const fn keyboard_input(source: KeyboardInput, state: f64) -> Self {
        Self::Keyboard(KeyboardEvent::Input { source, state })
    }

    /// A key pressed (`true`) or released (`false`), as 1 or 0.
    #[must_use]
    pub const fn keyboard_input_key(source: KeyboardInput, state: bool) -> Self {
        Self::keyboard_input(source, state as u64 as f64)
    }
}

impl BackendEvent {
    #[must_use]
    pub(crate) const fn wants_grab(&self) -> bool {
        match self {
            BackendEvent::Gamepad(gamepad_event) => gamepad_event.wants_grab(),
            BackendEvent::Keyboard(_) => false,
            BackendEvent::Mouse(mouse_event) => mouse_event.wants_grab(),
            BackendEvent::Focus(_) => false,
        }
    }
}

///////////////////
// // Gamepad // //
///////////////////

/// One event from one pad.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum GamepadEvent {
    /// The pad connected, including pads already plugged in at startup.
    /// Sent once per connection.
    Connected(GamepadId, PadModel),

    /// The pad disconnected. Nothing it held is released first.
    Disconnected(GamepadId),

    /// One of the pad's inputs changed.
    ///
    /// A release can arrive for a button that was never reported pressed:
    /// on web, the press that reveals a pad to the page is lost.
    Input {
        /// The pad it came from.
        device: GamepadId,
        /// The input, in standard-layout names.
        source: GamepadInput,
        /// The input's new value, as each [`GamepadInput`] describes.
        state: f64,
    },
}

impl GamepadEvent {
    #[must_use]
    const fn wants_grab(&self) -> bool {
        match self {
            GamepadEvent::Input { source, state, .. } => source.wants_grab() && state.abs() > 1e-3,
            _ => false,
        }
    }
}

/// A pad's input, in standard-layout names.
///
/// Buttons are 1 when pressed and 0 when released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum GamepadInput {
    /// The bottom face button.
    ActionSouth,
    /// The right face button.
    ActionEast,
    /// The top face button.
    ActionNorth,
    /// The left face button.
    ActionWest,
    /// The extra face button on six-button pads.
    ActionC,
    /// The extra face button on six-button pads.
    ActionZ,

    /// The left shoulder button.
    LeftShoulder,
    /// The right shoulder button.
    RightShoulder,

    /// The left centre button (select, back, view or share).
    Select,
    /// The right centre button (start, menu or options).
    Start,
    /// The guide or home button, where the platform passes it through.
    Mode,

    /// The left stick's click.
    LeftThumb,
    /// The right stick's click.
    RightThumb,

    /// The d-pad's up direction.
    DPadUp,
    /// The d-pad's down direction.
    DPadDown,
    /// The d-pad's left direction.
    DPadLeft,
    /// The d-pad's right direction.
    DPadRight,

    /// The left trigger, from 0 at rest to 1 fully pulled.
    LeftTrigger,
    /// The right trigger, from 0 at rest to 1 fully pulled.
    RightTrigger,

    /// The left stick's horizontal axis, from −1 to 1. No deadzone has been
    /// applied, so a stick at rest may read slightly off zero.
    LeftStickX,
    /// The left stick's vertical axis, as for
    /// [`LeftStickX`](Self::LeftStickX), with up positive.
    LeftStickY,

    /// The right stick's horizontal axis, as for
    /// [`LeftStickX`](Self::LeftStickX).
    RightStickX,
    /// The right stick's vertical axis, as for
    /// [`LeftStickX`](Self::LeftStickX), with up positive.
    RightStickY,
}

impl GamepadInput {
    #[must_use]
    const fn wants_grab(self) -> bool {
        match self {
            GamepadInput::ActionSouth => true,
            GamepadInput::ActionEast => true,
            GamepadInput::ActionNorth => true,
            GamepadInput::ActionWest => true,
            GamepadInput::ActionC => true,
            GamepadInput::ActionZ => true,
            GamepadInput::LeftShoulder => false,
            GamepadInput::RightShoulder => false,
            GamepadInput::Select => true,
            GamepadInput::Start => true,
            GamepadInput::Mode => false,
            GamepadInput::LeftThumb => true,
            GamepadInput::RightThumb => true,
            GamepadInput::DPadUp => true,
            GamepadInput::DPadDown => true,
            GamepadInput::DPadLeft => true,
            GamepadInput::DPadRight => true,
            GamepadInput::LeftTrigger => false,
            GamepadInput::RightTrigger => false,
            GamepadInput::LeftStickX => false,
            GamepadInput::LeftStickY => false,
            GamepadInput::RightStickX => false,
            GamepadInput::RightStickY => false,
        }
    }
}

/// A pad's ID, unique among the pads connected at once.
///
/// It's the backend's own index for the pad. A pad that disconnects and
/// comes back may get the same ID or another, and on web a different pad
/// taking a freed slot inherits that slot's ID, so matching a returning pad
/// needs its [`PadModel`] as well. On web even that isn't enough, since gilrs
/// keeps reporting the slot's first model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub struct GamepadId(u32);

impl GamepadId {
    /// Wraps a backend's index for a pad.
    #[must_use]
    pub const fn new(id: u32) -> Self {
        Self(id)
    }
}

/// What a backend knows about a pad when it connects.
///
/// Each field is `None` where the platform doesn't report it.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub struct PadModel {
    /// The device's own name, as the OS or browser reports it, rather than
    /// the name of the pad mapping applied to it.
    pub name: Option<String>,

    /// The USB vendor ID.
    pub vendor: Option<u16>,

    /// The USB product ID.
    pub product: Option<u16>,
}

////////////////////
// // Keyboard // //
////////////////////

/// A physical key, by its position on a US layout rather than the
/// character it types: the W3C key code, which winit re-exports as
/// `KeyCode`.
pub type KeyboardInput = keyboard_types::Code;

/// A physical key pressed or released.
///
/// Key repeats and synthetic events arrive as presses like any other, so a
/// press can come for a key that's already down.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum KeyboardEvent {
    Input {
        /// The key.
        source: KeyboardInput,

        /// 1 for a press, 0 for a release.
        state: f64,
    },
}

/////////////////
// // Mouse // //
/////////////////

/// A mouse input: a button, or one axis of scrolling or motion.
///
/// Buttons are 1 when pressed and 0 when released. Scrolling and motion are
/// deltas, sent as an x event then a y event, even when one of them is
/// zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum MouseInput {
    /// The left button.
    Left,
    /// The middle button, usually the wheel's click.
    Middle,
    /// The right button.
    Right,
    /// The back side button.
    Back,
    /// The forward side button.
    Forward,

    /// Horizontal scrolling in lines, as a notched wheel reports it
    /// natively, with winit's signs.
    ScrollLinesX,
    /// Vertical scrolling in lines, as for
    /// [`ScrollLinesX`](Self::ScrollLinesX).
    ScrollLinesY,

    /// Horizontal scrolling in physical pixels, as touchpads and browsers
    /// report it, with winit's signs. On web a wheel notch arrives as
    /// pixels too, at a size that depends on the display scale.
    ScrollPixelsX,
    /// Vertical scrolling in physical pixels, as for
    /// [`ScrollPixelsX`](Self::ScrollPixelsX).
    ScrollPixelsY,

    /// Horizontal relative motion, in the device's own units. It arrives
    /// whenever the platform reports it, unfocused included, and whether
    /// the OS's pointer acceleration is applied depends on the platform.
    MoveX,
    /// Vertical relative motion, with y down, as for
    /// [`MoveX`](Self::MoveX).
    MoveY,
}

impl MouseInput {
    #[must_use]
    const fn wants_grab(self) -> bool {
        match self {
            MouseInput::Left => true,
            MouseInput::Middle => true,
            MouseInput::Right => true,
            MouseInput::Back => true,
            MouseInput::Forward => true,
            MouseInput::ScrollLinesX => false,
            MouseInput::ScrollLinesY => false,
            MouseInput::ScrollPixelsX => false,
            MouseInput::ScrollPixelsY => false,
            MouseInput::MoveX => false,
            MouseInput::MoveY => false,
        }
    }
}

/// One raw mouse event.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "diagnostics", derive(serde::Deserialize))]
pub enum MouseEvent {
    /// The pointer grab was gained (`true`) or lost (`false`).
    Grab(bool),

    /// A button changed, or the mouse scrolled or moved.
    Input {
        /// The button or axis.
        source: MouseInput,

        /// The new value or delta, as each [`MouseInput`] describes.
        state: f64,
    },
}

impl MouseEvent {
    #[must_use]
    const fn wants_grab(&self) -> bool {
        match self {
            MouseEvent::Input { source, state } => source.wants_grab() && state.abs() > 1e-3,
            MouseEvent::Grab(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pad buttons a player presses to get back into the game.
    const GRABBING_PAD_BUTTONS: [GamepadInput; 14] = [
        GamepadInput::ActionSouth,
        GamepadInput::ActionEast,
        GamepadInput::ActionNorth,
        GamepadInput::ActionWest,
        GamepadInput::ActionC,
        GamepadInput::ActionZ,
        GamepadInput::Select,
        GamepadInput::Start,
        GamepadInput::LeftThumb,
        GamepadInput::RightThumb,
        GamepadInput::DPadUp,
        GamepadInput::DPadDown,
        GamepadInput::DPadLeft,
        GamepadInput::DPadRight,
    ];

    /// The mouse's buttons.
    const MOUSE_BUTTONS: [MouseInput; 5] =
        [MouseInput::Left, MouseInput::Middle, MouseInput::Right, MouseInput::Back, MouseInput::Forward];

    fn pad(source: GamepadInput, state: f64) -> BackendEvent {
        BackendEvent::gamepad_input(source, state, GamepadId::new(0))
    }

    #[test]
    fn pad_button_presses_want_the_grab_and_releases_do_not() {
        for button in GRABBING_PAD_BUTTONS {
            assert!(pad(button, 1.0).wants_grab(), "{button:?} pressed");
            assert!(!pad(button, 0.0).wants_grab(), "{button:?} released");
        }
    }

    #[test]
    fn easily_bumped_and_owned_pad_inputs_never_want_the_grab() {
        let never = [
            GamepadInput::LeftShoulder,
            GamepadInput::RightShoulder,
            GamepadInput::LeftTrigger,
            GamepadInput::RightTrigger,
            GamepadInput::Mode,
        ];
        for input in never {
            assert!(!pad(input, 1.0).wants_grab(), "{input:?} fully pressed");
        }
    }

    #[test]
    fn stick_motion_never_wants_the_grab() {
        let axes =
            [GamepadInput::LeftStickX, GamepadInput::LeftStickY, GamepadInput::RightStickX, GamepadInput::RightStickY];
        for axis in axes {
            for value in [-1.0, 0.3, 1.0] {
                assert!(!pad(axis, value).wants_grab(), "{axis:?} at {value}");
            }
        }
    }

    #[test]
    fn mouse_button_presses_want_the_grab_and_releases_do_not() {
        for button in MOUSE_BUTTONS {
            assert!(BackendEvent::mouse_input_key(button, true).wants_grab(), "{button:?} pressed");
            assert!(!BackendEvent::mouse_input_key(button, false).wants_grab(), "{button:?} released");
        }
    }

    #[test]
    fn mouse_motion_and_scrolling_never_want_the_grab() {
        let axes = [
            MouseInput::MoveX,
            MouseInput::MoveY,
            MouseInput::ScrollLinesX,
            MouseInput::ScrollLinesY,
            MouseInput::ScrollPixelsX,
            MouseInput::ScrollPixelsY,
        ];
        for axis in axes {
            for value in [-120.0, -1.0, 1.0, 120.0] {
                assert!(!BackendEvent::mouse_input(axis, value).wants_grab(), "{axis:?} by {value}");
            }
        }
    }

    #[test]
    fn keys_focus_grabs_and_connections_never_want_the_grab() {
        let model = PadModel { name: None, vendor: None, product: None };
        let events = [
            BackendEvent::keyboard_input_key(KeyboardInput::Space, true),
            BackendEvent::keyboard_input_key(KeyboardInput::Escape, true),
            BackendEvent::Focus(true),
            BackendEvent::Mouse(MouseEvent::Grab(false)),
            BackendEvent::gamepad_connect(model, GamepadId::new(0)),
            BackendEvent::gamepad_disconnect(GamepadId::new(0)),
        ];
        for event in events {
            assert!(!event.wants_grab(), "{event:?}");
        }
    }
}
