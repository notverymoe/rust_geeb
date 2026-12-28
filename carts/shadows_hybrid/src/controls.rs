//! The controls: what each button does, read from GEEB's controller, and
//! the table of them logged at startup.
//!
//! GEEB presents the keyboard and mouse, and any pad, as one controller in
//! its default layout, so each binding below is a pad button with keys
//! mapped onto it. Some buttons are chorded: held with the menu button,
//! Tab or Select, they do something else. Flying and looking are the
//! camera's own (`FlyCamera::fly`), from the sticks, shoulders, triggers,
//! d-pad up and down, and the stick clicks; the table lists them too.

use std::fmt::Write;

use geeb::input::{Controller, Digital};

/// One tick's worth of the cart's own controls.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Actions {
    pub(crate) flashlight: bool,
    pub(crate) strike: bool,
    /// Viewpoints to step through: positive for the next ones.
    pub(crate) viewpoint_steps: i64,
    pub(crate) pause: bool,
    pub(crate) debug_view: bool,
    pub(crate) capture: bool,
    /// Pick up a trash ball, or let the held one go.
    pub(crate) grab: bool,
    pub(crate) frame_time: bool,
}

impl Actions {
    /// The actions `controller` asked for this tick.
    pub(crate) fn read(controller: &Controller) -> Self {
        let menu = controller.menu;
        Self {
            flashlight: pressed(controller.face.north, menu, false),
            strike: pressed(controller.face.north, menu, true),
            viewpoint_steps: i64::from(controller.dir.east.presses) - i64::from(controller.dir.west.presses),
            pause: controller.face.south.presses > 0,
            debug_view: controller.face.east.presses > 0,
            capture: controller.r_trigger.state.presses > 0,
            grab: pressed(controller.face.west, menu, false),
            frame_time: controller.pause.presses > 0,
        }
    }
}

/// A press of `button` this tick, with the chord's `modifier` held when
/// `chorded`, or not held when not.
const fn pressed(button: Digital, modifier: Digital, chorded: bool) -> bool {
    button.presses > 0 && modifier.down == chorded
}

/// One line of the table: what it does, then the keys and mouse, then the
/// pad.
struct Control {
    action: &'static str,
    keyboard: &'static str,
    pad: &'static str,
}

/// Every control, the camera's first.
const CONTROLS: [Control; 15] = [
    Control { action: "Look", keyboard: "mouse", pad: "right stick" },
    Control { action: "Fly along the view and strafe", keyboard: "W A S D", pad: "left stick" },
    Control { action: "Sink and rise", keyboard: "Q, E", pad: "shoulders" },
    Control { action: "Boost", keyboard: "Left Shift", pad: "left stick click" },
    Control { action: "Slow, for a close look", keyboard: "hold right mouse or Z", pad: "left trigger" },
    Control { action: "Speed up and down", keyboard: "1, 3", pad: "d-pad up, down" },
    Control { action: "Next and previous viewpoint", keyboard: "2, 4", pad: "d-pad right, left" },
    Control { action: "Flashlight on and off", keyboard: "F", pad: "top face button" },
    Control { action: "Strike lightning", keyboard: "Tab + F", pad: "Select + top face button" },
    Control { action: "Pause the moving light and movers", keyboard: "Space", pad: "bottom face button" },
    Control { action: "Pick up a trash ball, or let go", keyboard: "R", pad: "left face button" },
    Control { action: "Debug view: off, volumes, counts", keyboard: "C", pad: "right face button" },
    Control { action: "Log the frame time, on and off", keyboard: "backquote", pad: "Start" },
    Control { action: "Log the camera pose", keyboard: "V or middle mouse", pad: "right stick click" },
    Control { action: "Save the frame as PNGs", keyboard: "left mouse or X", pad: "right trigger" },
];

/// Logs the table of controls, so they're on the console from the start:
/// the terminal natively, the browser's console on the web.
pub(crate) fn log() {
    let action = CONTROLS.iter().map(|c| c.action.len()).max().unwrap_or(0);
    let keyboard = CONTROLS.iter().map(|c| c.keyboard.len()).max().unwrap_or(0);
    let mut table = String::from("shadows: controls, keyboard and mouse, then pad:");
    for Control { action: what, keyboard: keys, pad } in &CONTROLS {
        // Writing into a `String` can't fail.
        let _ = write!(table, "\n  {what:<action$}  {keys:<keyboard$}  {pad}");
    }
    log::info!("{table}");
}
