//! The table of controls, logged at startup, so they're on the console
//! from the start: the terminal natively, the browser's console on the web.
//! The bindings themselves are read in `main.rs` and `camera.rs`; the
//! layout matches the `shadows_hybrid` cart's, less its flashlight and
//! trash balls.

use std::fmt::Write;

/// One line of the table: what it does, then the keys and mouse, then the
/// pad.
struct Control {
    action: &'static str,
    keyboard: &'static str,
    pad: &'static str,
}

/// Every control, the camera's first.
const CONTROLS: [Control; 13] = [
    Control { action: "Look", keyboard: "mouse", pad: "right stick" },
    Control { action: "Fly along the view and strafe", keyboard: "W A S D", pad: "left stick" },
    Control { action: "Sink and rise", keyboard: "Q, E", pad: "shoulders" },
    Control { action: "Boost", keyboard: "Left Shift", pad: "left stick click" },
    Control { action: "Slow, for a close look", keyboard: "hold right mouse or Z", pad: "left trigger" },
    Control { action: "Speed up and down", keyboard: "1, 3", pad: "d-pad up, down" },
    Control { action: "Next and previous viewpoint", keyboard: "2, 4", pad: "d-pad right, left" },
    Control { action: "Strike lightning", keyboard: "Tab + F", pad: "Select + top face button" },
    Control { action: "Pause the moving light and movers", keyboard: "Space", pad: "bottom face button" },
    Control { action: "Debug view: off, volumes, counts", keyboard: "C", pad: "right face button" },
    Control { action: "Log the frame time, on and off", keyboard: "backquote", pad: "Start" },
    Control { action: "Log the camera pose", keyboard: "V or middle mouse", pad: "right stick click" },
    Control { action: "Save the frame as PNGs", keyboard: "left mouse or X", pad: "right trigger" },
];

/// Logs the table of controls.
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
