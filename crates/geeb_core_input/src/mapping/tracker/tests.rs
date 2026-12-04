//! Tests for [`Tracker`] and [`SourceState`]: thresholds,
//! hysteresis, holders, momentary bindings, releases and motion.
//!
//! Values are exact in binary, so their comparisons are exact.

use super::*;
use crate::backend::{GamepadId, GamepadInput, KeyboardInput, MouseInput};

const PRESS_EAST: Option<Edge> = Some(Edge::Press(ControllerInput::LAnalogStickEast));
const RELEASE_EAST: Option<Edge> = Some(Edge::Release(ControllerInput::LAnalogStickEast));
const PRESS_WEST: Option<Edge> = Some(Edge::Press(ControllerInput::LAnalogStickWest));
const RELEASE_WEST: Option<Edge> = Some(Edge::Release(ControllerInput::LAnalogStickWest));

/// A stick axis: east above 0.5, west below −0.5, each released by the
/// default band nearer to rest.
const fn axis(scale: f64) -> Binding {
    Binding::axis(ControllerInput::LAnalogStickEast, ControllerInput::LAnalogStickWest).scaled(scale)
}

/// A stick axis with a hysteresis band on each side: east pressed above
/// 0.75 and released at 0.25, west mirrored.
const BANDED_AXIS: Binding = Binding {
    above: BindingTarget { input: ControllerInput::LAnalogStickEast, release: 0.25, press: 0.75 },
    below: Some(BindingTarget { input: ControllerInput::LAnalogStickWest, release: -0.25, press: -0.75 }),
    scale: 1.0,
    momentary: false,
};

/// A button or key on the d-pad's north, with nothing below zero.
const BUTTON: Binding = Binding::button(ControllerInput::DirNorth);

/// Scrolling as momentary taps: north above 0.5, south below −0.5.
const SCROLL: Binding = Binding::axis(ControllerInput::DirNorth, ControllerInput::DirSouth).momentary();

/// A source at rest, as its first event creates it.
const fn at_rest() -> SourceState {
    SourceState::at_rest(BUTTON)
}

const W: SourceKey = SourceKey::Keyboard(KeyboardInput::KeyW);
const UP: SourceKey = SourceKey::Keyboard(KeyboardInput::ArrowUp);
const LEFT_CLICK: SourceKey = SourceKey::Mouse(MouseInput::Left);
const SCROLL_Y: SourceKey = SourceKey::Mouse(MouseInput::ScrollLinesY);

/// Pad `id`'s south button.
const fn south(id: u32) -> SourceKey {
    SourceKey::Gamepad(GamepadInput::ActionSouth, GamepadId::new(id))
}

/// Pad `id`'s left stick's x.
const fn stick_x(id: u32) -> SourceKey {
    SourceKey::Gamepad(GamepadInput::LeftStickX, GamepadId::new(id))
}

// Thresholds and hysteresis, on one source.

#[test]
fn axis_presses_each_side_past_its_threshold() {
    let mut source = at_rest();
    assert_eq!(source.update(0.75, axis(1.0)), (None, PRESS_EAST));
    assert_eq!(source.update(0.0, axis(1.0)), (None, RELEASE_EAST));
    assert_eq!(source.update(-0.75, axis(1.0)), (PRESS_WEST, None));
    assert_eq!(source.update(0.0, axis(1.0)), (RELEASE_WEST, None));
}

#[test]
fn axis_swinging_through_zero_releases_one_side_and_presses_the_other() {
    let mut source = at_rest();
    source.update(1.0, axis(1.0));
    assert_eq!(source.update(-1.0, axis(1.0)), (PRESS_WEST, RELEASE_EAST));
    assert_eq!(source.update(1.0, axis(1.0)), (RELEASE_WEST, PRESS_EAST));
}

#[test]
fn rest_and_exact_thresholds_trigger_nothing() {
    let mut source = at_rest();
    for value in [0.0, 0.5, -0.5] {
        assert_eq!(source.update(value, axis(1.0)), (None, None), "{value}");
    }
}

#[test]
fn repeated_values_report_no_edges() {
    let mut source = at_rest();
    source.update(1.0, BUTTON);
    assert_eq!(source.update(1.0, BUTTON), (None, None));
    source.update(0.0, BUTTON);
    assert_eq!(source.update(0.0, BUTTON), (None, None));
}

#[test]
fn button_without_a_target_below_zero_reports_only_above() {
    let mut source = at_rest();
    assert_eq!(source.update(1.0, BUTTON), (None, Some(Edge::Press(ControllerInput::DirNorth))));
    assert_eq!(source.update(-1.0, BUTTON), (None, Some(Edge::Release(ControllerInput::DirNorth))));
}

#[test]
fn negative_scale_swaps_the_sides_and_is_stored() {
    let mut source = at_rest();
    assert_eq!(source.update(0.75, axis(-1.0)), (PRESS_WEST, None));
    assert_eq!(source.value, -0.75);
}

#[test]
fn default_band_releases_nearer_to_rest_on_each_side() {
    let mut source = at_rest();
    source.update(1.0, axis(1.0));
    assert_eq!(source.update(0.4375, axis(1.0)), (None, None), "inside the band");
    assert_eq!(source.update(0.375, axis(1.0)), (None, RELEASE_EAST), "past the band");

    source.update(-1.0, axis(1.0));
    assert_eq!(source.update(-0.4375, axis(1.0)), (None, None));
    assert_eq!(source.update(-0.375, axis(1.0)), (RELEASE_WEST, None));
}

#[test]
fn rising_into_the_band_from_rest_presses_nothing() {
    let mut source = at_rest();
    for value in [0.5, 0.75, -0.5, -0.75] {
        assert_eq!(source.update(value, BANDED_AXIS), (None, None), "{value}");
    }
}

#[test]
fn falling_into_the_band_while_held_releases_nothing() {
    let mut source = at_rest();
    assert_eq!(source.update(1.0, BANDED_AXIS), (None, PRESS_EAST));
    assert_eq!(source.update(0.5, BANDED_AXIS), (None, None));
    assert_eq!(source.update(0.25, BANDED_AXIS), (None, RELEASE_EAST), "released at the release threshold");

    assert_eq!(source.update(-1.0, BANDED_AXIS), (PRESS_WEST, None));
    assert_eq!(source.update(-0.5, BANDED_AXIS), (None, None));
    assert_eq!(source.update(-0.25, BANDED_AXIS), (RELEASE_WEST, None));
}

#[test]
fn wobbling_across_the_press_threshold_presses_once() {
    let mut source = at_rest();
    let mut presses = 0;
    let mut releases = 0;
    for value in [0.8, 0.7, 0.8, 0.7, 0.8, 0.7] {
        match source.update(value, BANDED_AXIS) {
            (None, Some(Edge::Press(_))) => presses += 1,
            (None, Some(Edge::Release(_))) => releases += 1,
            _ => {}
        }
    }
    assert_eq!((presses, releases), (1, 0));
}

#[test]
fn release_returns_each_held_side_and_rests() {
    let mut source = at_rest();
    source.update(-1.0, axis(1.0));
    assert_eq!(source.release(), (RELEASE_WEST, None));
    assert_eq!(source, SourceState::at_rest(axis(1.0)));
    assert_eq!(source.release(), (None, None), "nothing left to release");
}

// Holders, across sources.

#[test]
fn second_holder_is_not_a_second_press() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(UP, BUTTON, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (2, 1, 0));

    tracker.update(W, BUTTON, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (1, 1, 0), "still held by the other key");

    tracker.update(UP, BUTTON, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1));
}

#[test]
fn release_without_a_press_counts_nothing() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 0, 0));
}

#[test]
fn pads_hold_the_same_button_separately() {
    let mut tracker = Tracker::default();
    tracker.update(south(0), BUTTON, 1.0);
    tracker.update(south(1), BUTTON, 1.0);
    tracker.update(south(0), BUTTON, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (1, 1, 0), "the second pad still holds it");
}

// Rebinding a held source.

#[test]
fn rebinding_a_held_entry_releases_its_old_target() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(W, Binding::button(ControllerInput::DirSouth), 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "the old target is let go");
    assert_eq!(tracker.counts(ControllerInput::DirSouth), (1, 1, 0), "the new one is pressed");
}

#[test]
fn rebinding_onto_the_same_target_is_not_a_tap() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(W, BUTTON.scaled(2.0), 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (1, 1, 0));
}

// Momentary bindings.

#[test]
fn momentary_event_is_one_press_and_one_release() {
    let mut tracker = Tracker::default();
    tracker.update(SCROLL_Y, SCROLL, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1));
    assert_eq!(tracker.counts(ControllerInput::DirSouth), (0, 0, 0));

    tracker.update(SCROLL_Y, SCROLL, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 2, 2), "each event taps again");
}

#[test]
fn momentary_negative_value_taps_the_side_below() {
    let mut tracker = Tracker::default();
    tracker.update(SCROLL_Y, SCROLL, -1.0);
    assert_eq!(tracker.counts(ControllerInput::DirSouth), (0, 1, 1));
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 0, 0));
}

#[test]
fn momentary_tap_on_a_held_target_counts_nothing() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(SCROLL_Y, SCROLL, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (1, 1, 0), "still held by W, with no second press");
}

#[test]
fn momentary_event_of_several_notches_is_one_tap() {
    let mut tracker = Tracker::default();
    tracker.update(SCROLL_Y, SCROLL, -2.0);
    assert_eq!(tracker.counts(ControllerInput::DirSouth), (0, 1, 1));
}

#[test]
fn momentary_entry_is_left_at_rest() {
    let mut tracker = Tracker::default();
    tracker.update(SCROLL_Y, SCROLL, 1.0);
    let source = &tracker.sources[&SCROLL_Y];
    assert!(!source.held_above && !source.held_below);

    tracker.release_all();
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "releasing everything finds nothing held");
}

// Removing a device.

#[test]
fn removing_a_pad_releases_everything_it_held() {
    let mut tracker = Tracker::default();
    tracker.update(south(0), BUTTON, 1.0);
    tracker.update(stick_x(0), axis(1.0), -1.0);

    tracker.remove_device(DeviceId::Gamepad(GamepadId::new(0)));
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "the button");
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickWest), (0, 1, 1), "the stick's held side");
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickEast), (0, 0, 0), "the stick's other side");
    assert_eq!(tracker.tracked(), 0, "the pad's state is forgotten");
}

#[test]
fn removing_a_pad_leaves_other_sources_holding() {
    let mut tracker = Tracker::default();
    tracker.update(south(0), BUTTON, 1.0);
    tracker.update(south(1), BUTTON, 1.0);
    tracker.update(W, BUTTON, 1.0);

    tracker.remove_device(DeviceId::Gamepad(GamepadId::new(0)));
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (2, 1, 0), "still held by the other pad and W");
    assert_eq!(tracker.tracked(), 2, "only the removed pad's state is forgotten");

    tracker.update(south(1), BUTTON, 0.0);
    tracker.update(W, BUTTON, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1));
}

#[test]
fn removing_a_device_with_nothing_held_counts_nothing() {
    let mut tracker = Tracker::default();
    tracker.update(south(0), BUTTON, 1.0);
    tracker.update(south(0), BUTTON, 0.0);
    tracker.update(stick_x(0), axis(1.0), 0.25);

    tracker.remove_device(DeviceId::Gamepad(GamepadId::new(0)));
    tracker.remove_device(DeviceId::Gamepad(GamepadId::new(7)));
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "only the tap before it");
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickEast), (0, 0, 0), "the stick was inside its threshold");
    assert_eq!(tracker.tracked(), 0);
}

#[test]
fn removed_pad_starts_from_rest() {
    let mut tracker = Tracker::default();
    tracker.update(south(0), BUTTON, 1.0);
    tracker.remove_device(DeviceId::Gamepad(GamepadId::new(0)));

    tracker.update(south(0), BUTTON, 0.0);
    assert_eq!(
        tracker.counts(ControllerInput::DirNorth),
        (0, 1, 1),
        "a release from before the removal counts nothing"
    );

    tracker.update(south(0), BUTTON, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (1, 2, 1), "pressed again");
}

#[test]
fn removing_keyboard_and_mouse_releases_both_and_their_motion() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(LEFT_CLICK, BUTTON, 1.0);
    tracker.update(stick_x(0), axis(1.0), 1.0);
    tracker.add_motion(DVec2::new(3.0, -1.0));

    tracker.remove_device(DeviceId::KeyboardAndMouse);
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "W and the click, released once");
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickEast), (1, 1, 0), "the pad still holds its stick");
    assert_eq!(tracker.tracked(), 1);
    assert_eq!(tracker.motion(), DVec2::ZERO);
}

// Releasing everything.

#[test]
fn release_all_drops_motion_already_summed() {
    let mut tracker = Tracker::default();
    tracker.add_motion(DVec2::new(3.0, -1.0));
    tracker.release_all();
    assert_eq!(tracker.motion(), DVec2::ZERO);
}

// What each tick reads.

#[test]
fn motion_sums_every_delta_until_taken() {
    let mut tracker = Tracker::default();
    tracker.add_motion(DVec2::new(3.0, -1.0));
    tracker.add_motion(DVec2::ZERO);
    tracker.add_motion(DVec2::new(-5.0, 4.0));
    assert_eq!(tracker.take_motion(), DVec2::new(-2.0, 3.0));
    assert_eq!(tracker.take_motion(), DVec2::ZERO, "taking resets it");
}

#[test]
fn magnitudes_keep_the_largest_source_on_each_side() {
    let mut tracker = Tracker::default();
    tracker.update(stick_x(0), axis(1.0), 0.25);
    tracker.update(stick_x(1), axis(1.0), 0.75);
    tracker.update(stick_x(2), axis(1.0), -0.25);
    tracker.update(stick_x(3), axis(1.0), -0.5);

    let magnitude = tracker.magnitudes();
    assert_eq!(magnitude[ControllerInput::LAnalogStickEast], 0.75, "the largest above, not the sum");
    assert_eq!(magnitude[ControllerInput::LAnalogStickWest], 0.5, "the largest below, not the sum");
}

// One target's holding and settling.

#[test]
fn target_holders_count_no_edges() {
    let mut target = TargetState::default();
    target.hold();
    target.hold();
    target.let_go();
    assert_eq!((target.holders, target.presses, target.releases), (1, 0, 0), "edges come from settling");
}

#[test]
fn target_let_go_with_no_holders_does_nothing() {
    let mut target = TargetState::default();
    target.let_go();
    assert_eq!(target, TargetState::default());
}

#[test]
fn target_settle_counts_only_changes() {
    let mut target = TargetState::default();
    target.settle(true);
    target.settle(true);
    assert_eq!((target.down, target.presses, target.releases), (true, 1, 0));
    target.settle(false);
    target.settle(false);
    assert_eq!((target.down, target.presses, target.releases), (false, 1, 1));
}

#[test]
fn target_take_reports_and_resets_counts_only() {
    let mut target = TargetState { holders: 1, down: true, presses: 2, releases: 1 };
    assert_eq!(target.take(), Digital { down: true, presses: 2, releases: 1 });
    assert_eq!(target, TargetState { holders: 1, down: true, presses: 0, releases: 0 });
}

#[test]
fn target_take_saturates() {
    let mut target =
        TargetState { holders: 0, down: false, presses: u64::from(u16::MAX) + 10, releases: u64::from(u16::MAX) + 10 };
    let digital = target.take();
    assert_eq!((digital.presses, digital.releases), (u16::MAX, u16::MAX));
}

#[test]
fn release_all_is_one_release_whatever_the_holders() {
    let mut tracker = Tracker::default();
    tracker.update(W, BUTTON, 1.0);
    tracker.update(UP, BUTTON, 1.0);
    tracker.release_all();
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1));

    tracker.release_all();
    assert_eq!(tracker.counts(ControllerInput::DirNorth), (0, 1, 1), "nothing held, nothing released");
}

// Opposite directions cancel.

const A: SourceKey = SourceKey::Keyboard(KeyboardInput::KeyA);
const D: SourceKey = SourceKey::Keyboard(KeyboardInput::KeyD);
const WEST: Binding = Binding::button(ControllerInput::DirWest);
const EAST: Binding = Binding::button(ControllerInput::DirEast);

#[test]
fn pressing_the_opposite_releases_the_first() {
    let mut tracker = Tracker::default();
    tracker.update(A, WEST, 1.0);
    tracker.update(D, EAST, 1.0);
    assert_eq!(tracker.counts(ControllerInput::DirWest), (1, 1, 1), "still held, but released");
    assert_eq!(tracker.counts(ControllerInput::DirEast), (1, 0, 0), "held, but never down");
    assert!(!tracker.take_digital(ControllerInput::DirWest).down);
    assert!(!tracker.take_digital(ControllerInput::DirEast).down);
}

#[test]
fn letting_go_of_the_opposite_presses_the_first_again() {
    let mut tracker = Tracker::default();
    tracker.update(A, WEST, 1.0);
    tracker.update(D, EAST, 1.0);
    tracker.update(D, EAST, 0.0);
    assert_eq!(tracker.counts(ControllerInput::DirWest), (1, 2, 1), "a tap on the opposite is a release and a press");
    assert_eq!(tracker.counts(ControllerInput::DirEast), (0, 0, 0));
    assert!(tracker.take_digital(ControllerInput::DirWest).down);
}

#[test]
fn a_pad_cancels_a_key_on_the_other_side() {
    let mut tracker = Tracker::default();
    let dpad_right = SourceKey::Gamepad(GamepadInput::DPadRight, GamepadId::new(0));
    tracker.update(A, WEST, 1.0);
    tracker.update(dpad_right, EAST, 1.0);
    assert!(!tracker.take_digital(ControllerInput::DirWest).down);
    assert!(!tracker.take_digital(ControllerInput::DirEast).down);
}

#[test]
fn a_stick_axis_swinging_across_never_holds_both() {
    let mut tracker = Tracker::default();
    tracker.update(stick_x(0), axis(1.0), 1.0);
    tracker.update(stick_x(0), axis(1.0), -1.0);
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickEast), (0, 1, 1));
    assert_eq!(tracker.counts(ControllerInput::LAnalogStickWest), (1, 1, 0));
}

#[test]
fn face_buttons_never_cancel() {
    let mut tracker = Tracker::default();
    tracker.update(W, Binding::button(ControllerInput::FaceNorth), 1.0);
    tracker.update(UP, Binding::button(ControllerInput::FaceSouth), 1.0);
    assert!(tracker.take_digital(ControllerInput::FaceNorth).down);
    assert!(tracker.take_digital(ControllerInput::FaceSouth).down);
}

#[test]
fn release_all_counts_no_release_for_a_cancelled_pair() {
    let mut tracker = Tracker::default();
    tracker.update(A, WEST, 1.0);
    tracker.update(D, EAST, 1.0);
    tracker.release_all();
    assert_eq!(tracker.counts(ControllerInput::DirWest), (0, 1, 1), "released once, by the cancel");
    assert_eq!(tracker.counts(ControllerInput::DirEast), (0, 0, 0));
}
