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
