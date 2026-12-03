//! Tests for [`FrameCheckpoints`] and [`FrameTiming`].
//!
//! The checkpoints' stages are set through the `_at` methods, so their times
//! are exact offsets from `start`. `FrameTiming`'s own marks read the clock,
//! so the tests of what it holds after a present, an abandoned redraw or
//! between redraws compare the instants each mark returns with the ones it
//! stored, and check only the order of the rest.

use super::*;

/// Returns `n` milliseconds.
const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Returns a frame's four stages, in order.
const fn stages(frame: &FrameCheckpoints) -> [Instant; 4] {
    [frame.redraw_requested(), frame.acquired(), frame.present_called(), frame.present_finished()]
}

/// Runs one whole redraw through `timing`'s own marks, as `on_redraw` does
/// when it presents, and returns the instant each mark returned.
fn present(timing: &mut FrameTiming) -> [Instant; 4] {
    [timing.mark_redraw(), timing.mark_acquired(), timing.mark_present_called(), timing.mark_present_finished()]
}

/// Nothing has been drawn or presented before the first redraw, which is
/// what init sees.
#[test]
fn starts_with_no_frames() {
    let timing = FrameTiming::default();
    assert!(timing.current().is_none());
    assert!(timing.previous().is_none());
}

/// A new frame has every stage at its `RedrawRequested`, so an unreached
/// stage takes no time.
#[test]
fn new_frame_holds_its_redraw_time_in_every_stage() {
    let start = Instant::now();
    let frame = FrameCheckpoints::new(start);
    assert_eq!(stages(&frame), [start; 4]);
    assert_eq!(frame.present_took(), Duration::ZERO);
}

/// Each mark sets its own stage and moves every later one up to it, so
/// while the cart runs, the present's stages hold the acquire and the
/// present takes no time.
#[test]
fn marks_move_the_later_stages_up() {
    let start = Instant::now();
    let mut frame = FrameCheckpoints::new(start);

    frame.mark_acquired_at(start + ms(2));
    assert_eq!(stages(&frame), [start, start + ms(2), start + ms(2), start + ms(2)]);
    assert_eq!(frame.present_took(), Duration::ZERO);

    frame.mark_present_called_at(start + ms(9));
    assert_eq!(stages(&frame), [start, start + ms(2), start + ms(9), start + ms(9)]);

    frame.mark_present_finished_at(start + ms(10));
    assert_eq!(stages(&frame), [start, start + ms(2), start + ms(9), start + ms(10)]);
}

/// The present's duration runs from its call to its return, not from the
/// acquire.
#[test]
fn present_took_runs_from_call_to_return() {
    let start = Instant::now();
    let mut frame = FrameCheckpoints::new(start);
    frame.mark_acquired_at(start + ms(1));
    frame.mark_present_called_at(start + ms(12));
    frame.mark_present_finished_at(start + ms(15));
    assert_eq!(frame.present_took(), ms(3));
}

/// A new redraw replaces a current frame left over from one that never
/// finished, and leaves the previous frame alone.
#[test]
fn redraw_replaces_a_leftover_current_frame() {
    let start = Instant::now();
    let mut timing = FrameTiming::default();
    timing.mark_time_redraw_at(start);
    timing.mark_time_redraw_at(start + ms(16));
    assert_eq!(timing.current().map(FrameCheckpoints::redraw_requested), Some(start + ms(16)));
    assert!(timing.previous().is_none());
}

/// A redraw that presents becomes the previous frame, with the instants
/// its marks returned, including the acquire `dt` is measured from. It
/// leaves no current frame behind, which is what the fallback tick sees.
#[test]
fn presented_frame_becomes_previous() {
    let mut timing = FrameTiming::default();
    let marked = present(&mut timing);

    assert!(timing.current().is_none());
    let previous = timing.previous().expect("the frame presented");
    assert_eq!(stages(previous), marked);
    assert!(marked.is_sorted());
}

/// During a redraw, the current frame is the one being drawn, and the
/// previous frame is still the last one presented.
#[test]
fn redraw_in_progress_keeps_the_last_present() {
    let mut timing = FrameTiming::default();
    let first = present(&mut timing);
    let redraw = timing.mark_redraw();
    let acquired = timing.mark_acquired();

    let current = timing.current().expect("a redraw is in progress");
    assert_eq!(stages(current), [redraw, acquired, acquired, acquired]);
    assert_eq!(timing.previous().map(stages), Some(first));
}

/// A redraw that doesn't present leaves no current frame, and doesn't
/// replace the last frame that presented, so the next frame's wait is
/// measured from a present that really happened.
#[test]
fn abandoned_redraw_keeps_the_last_present() {
    let mut timing = FrameTiming::default();
    let first = present(&mut timing);
    timing.mark_redraw();
    timing.mark_acquired();
    timing.mark_present_abandoned();

    assert!(timing.current().is_none());
    assert_eq!(timing.previous().map(stages), Some(first));
}

/// Marks without a current frame only read the clock: they don't start a
/// frame, and the present's return doesn't clear the previous one.
#[test]
fn marks_without_a_current_frame_change_nothing() {
    let mut timing = FrameTiming::default();
    let first = present(&mut timing);
    timing.mark_acquired();
    timing.mark_present_called();
    timing.mark_present_finished();

    assert!(timing.current().is_none());
    assert_eq!(timing.previous().map(stages), Some(first));
}
