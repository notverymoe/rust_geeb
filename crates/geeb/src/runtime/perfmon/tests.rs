//! Tests for [`PerfMon`], with frames pushed at exact times.
//!
//! Each test starts from an empty monitor with a one-second period. Times are
//! offsets from `start`, so every average is compared exactly.

use super::*;

const PERIOD: Duration = Duration::from_secs(1);

/// Returns an empty monitor and the time its frames are measured from.
fn monitor() -> (PerfMon, Timestamp) {
    (PerfMon::new(PERIOD), Timestamp::now_fallback())
}

/// Returns `n` milliseconds.
const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Pushes a frame every `step` milliseconds from `from` to `to` inclusive,
/// as offsets from `start`.
fn push_every(monitor: &mut PerfMon, start: Timestamp, from: u64, to: u64, step: u64) {
    for at in (from..=to).step_by(usize::try_from(step).expect("a small step")) {
        monitor.push_sample(start.after(ms(at)));
    }
}

#[test]
fn starts_with_no_average() {
    let (monitor, _) = monitor();
    assert_eq!(monitor.average_frame_time(), None);
}

/// Frames that span less than the period give no average, however many
/// there are.
#[test]
fn no_average_until_a_full_period_has_passed() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 992, 16);
    assert_eq!(monitor.average_frame_time(), None);
}

/// The first frame that puts the oldest a full period back fills the window,
/// and the average is the span over the intervals.
#[test]
fn steady_frames_average_their_interval_once_filled() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 1008, 16);
    assert_eq!(monitor.average_frame_time(), Some(ms(16)));
}

/// The interval that crosses the window's start counts whole: at 1100 ms,
/// the window holds 0 → 600 (ending inside it) and 600 → 1100.
#[test]
fn interval_crossing_the_window_start_counts() {
    let (mut monitor, start) = monitor();
    for at in [0, 600, 1100] {
        monitor.push_sample(start.after(ms(at)));
    }
    assert_eq!(monitor.average_frame_time(), Some(ms(550)));
}

/// Intervals that ended more than a period ago leave the window: after a
/// second of 20 ms frames, the earlier 10 ms frames no longer count.
#[test]
fn old_intervals_slide_out_of_the_window() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 2000, 10);
    assert_eq!(monitor.average_frame_time(), Some(ms(10)));

    push_every(&mut monitor, start, 2020, 3100, 20);
    assert_eq!(monitor.average_frame_time(), Some(ms(20)));
}

/// A hitch longer than the period pushes every earlier frame out, but its
/// own interval stays, as the window's only one.
#[test]
fn hitch_longer_than_the_period_is_the_whole_window() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 1008, 16);
    monitor.push_sample(start.after(ms(2508)));
    assert_eq!(monitor.average_frame_time(), Some(ms(1500)));
}

/// A new frame replaces the average read before it, rather than leaving the
/// cached one.
#[test]
fn new_frame_updates_a_read_average() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 1000, 10);
    assert_eq!(monitor.average_frame_time(), Some(ms(10)));

    // A frame a full second later leaves only 1000 → 2000 in the window.
    monitor.push_sample(start.after(ms(2000)));
    assert_eq!(monitor.average_frame_time(), Some(ms(1000)));
}

/// After an idle stretch empties the window, the average is `None` again
/// until a fresh period has passed.
#[test]
fn reset_clears_until_a_fresh_period_passes() {
    let (mut monitor, start) = monitor();
    push_every(&mut monitor, start, 0, 1008, 16);
    monitor.reset();
    assert_eq!(monitor.average_frame_time(), None);

    push_every(&mut monitor, start, 5000, 5992, 16);
    assert_eq!(monitor.average_frame_time(), None);

    monitor.push_sample(start.after(ms(6008)));
    assert_eq!(monitor.average_frame_time(), Some(ms(16)));
}
