use super::*;
use crate::sample::{Present, Timing};

/// Converts milliseconds to a duration.
fn ms(value: f64) -> Duration {
    Duration::from_secs_f64(value / 1000.0)
}

/// How long a loop that never waits waits, in milliseconds: under 5% of a
/// 60 Hz interval.
const NO_WAIT: f64 = 0.2;

/// A redraw that acquired at `at` milliseconds, with `dt` covering
/// `interval`, and the previous present called `wait` milliseconds before.
fn redraw_after(at: f64, interval: f64, wait: f64) -> Sample {
    Sample {
        kind: RunKind::Redraw,
        entry: ms(at),
        dt: Some(ms(interval)),
        timing: Some(Timing {
            redraw_requested: ms(at),
            acquired: ms(at),
            present: Some(Present { called: ms(at - wait), took: ms(0.1) }),
        }),
        cart: Duration::ZERO,
        event: None,
        timeline: None,
        raf: None,
        average: None,
    }
}

/// A redraw that acquired at `at` milliseconds, in a loop that never waits.
fn redraw(at: f64, interval: f64) -> Sample {
    redraw_after(at, interval, NO_WAIT)
}

/// Redraws separated by `intervals`, starting at 100 ms, each waiting `wait`
/// milliseconds.
fn redraws_after(intervals: &[f64], wait: f64) -> Vec<Sample> {
    let mut at = 100.0;
    intervals
        .iter()
        .map(|&interval| {
            at += interval;
            redraw_after(at, interval, wait)
        })
        .collect()
}

/// Redraws separated by `intervals`, in a loop that never waits.
fn redraws(intervals: &[f64]) -> Vec<Sample> {
    redraws_after(intervals, NO_WAIT)
}

/// Twelve redraws at 60 Hz: past the warm-up, with the typical interval
/// settled.
fn settled() -> Vec<f64> {
    vec![16.7; 12]
}

/// Returns each run's flags.
fn flags(samples: &[Sample]) -> Vec<Flags> {
    analyse(samples).iter().map(|derived| derived.flags).collect()
}

/// A steady rate is flagged only while the typical interval warms up, and
/// the typical interval is the rate.
#[test]
fn steady_runs_are_unflagged_after_warm_up() {
    let derived = analyse(&redraws(&[16.7; 20]));
    // The first run has no interval, and the next eight warm the average.
    assert!(derived[0].flags.is_empty());
    assert!(derived[1..=8].iter().all(|run| run.flags == Flags::WARMUP));
    assert!(derived[9..].iter().all(|run| run.flags.is_empty()));
    assert!(derived[19].typical.unwrap().abs_diff(ms(16.7)) < ms(0.01));
}

/// A slow frame followed by back-to-back frames: a slow interval, then a
/// burst, then steady runs again.
#[test]
fn catch_up_after_a_slow_interval_is_a_burst() {
    let mut intervals = settled();
    intervals.extend([45.0, 2.0, 2.0, 16.7, 16.7]);
    let marks = flags(&redraws(&intervals));
    assert_eq!(marks[12], Flags::SLOW);
    assert_eq!(marks[13..15], [Flags::BURST; 2]);
    assert!(marks[15..].iter().all(|run| run.is_empty()));
}

/// Catch-up frames don't drag the typical interval down.
#[test]
fn bursts_leave_the_typical_interval_alone() {
    let mut intervals = settled();
    intervals.extend([45.0, 2.0, 2.0, 16.7]);
    let derived = analyse(&redraws(&intervals));
    assert!(derived[15].typical.unwrap().abs_diff(ms(16.7)) < ms(0.01));
}

/// Three frames of 1.35 typical intervals are none of them slow, but the
/// loop falls behind, so the short frame after them is a burst.
#[test]
fn catch_up_after_a_spread_slowdown_is_a_burst() {
    let mut intervals = settled();
    intervals.extend([22.5, 22.5, 22.5, 5.0, 16.7]);
    let marks = flags(&redraws(&intervals));
    assert!(marks[12..15].iter().all(|run| run.is_empty()));
    assert_eq!(marks[15], Flags::BURST);
}

/// In a loop that never waits, a spread slowdown keeps adding to hitch
/// compensation's lateness, past the half interval that arms its floor.
#[test]
fn lateness_grows_when_the_loop_does_not_wait() {
    let mut intervals = settled();
    intervals.extend([22.5, 22.5, 22.5]);
    let derived = analyse(&redraws(&intervals));
    assert!(derived[12].late < derived[13].late && derived[13].late < derived[14].late);
    assert!(derived[14].late > ms(16.7 * 0.5));
}

/// A loop that waits on the display isn't behind it, so every run that
/// waited resets hitch compensation's lateness, while the drift still flags
/// the catch-up.
#[test]
fn waiting_resets_lateness_but_not_the_flags() {
    let mut intervals = settled();
    intervals.extend([22.5, 22.5, 22.5, 5.0]);
    let derived = analyse(&redraws_after(&intervals, 16.0));
    assert!(derived[12..].iter().all(|run| run.late == Duration::ZERO));
    assert_eq!(derived[15].flags, Flags::BURST);
}

/// When the typical interval restarts, lateness starts over with it.
#[test]
fn lateness_restarts_with_the_typical_interval() {
    let mut intervals = settled();
    intervals.extend([40.0; 4]);
    let derived = analyse(&redraws(&intervals));
    assert!(derived[14].late > Duration::ZERO);
    assert_eq!(derived[15].typical, None);
    assert_eq!(derived[15].late, Duration::ZERO);
}

/// A short interval with nothing slow before it is just a short interval.
#[test]
fn short_interval_alone_is_not_a_burst() {
    let mut intervals = settled();
    intervals.push(8.0);
    assert!(flags(&redraws(&intervals))[12].is_empty());
}

/// An interval across a fallback tick is marked as such, and isn't judged
/// slow or a stall, though it's longer than both.
#[test]
fn fallback_tick_breaks_the_interval() {
    let mut samples = redraws(&settled());
    samples.push(Sample { kind: RunKind::Tick, timing: None, ..samples[11] });
    samples.push(redraw(100.0 + 12.0 * 16.7 + 120.0, 120.0));
    let marks = flags(&samples);
    assert!(marks[12].is_empty());
    assert_eq!(marks[13], Flags::AFTER_TICK);
}

/// An interval longer than `max_dt` between redraws is a stall, and slow.
#[test]
fn interval_over_max_dt_is_a_stall() {
    let mut intervals = settled();
    intervals.push(70.0);
    let marks = flags(&redraws(&intervals));
    assert!(marks[12].contains(Flags::STALL) && marks[12].contains(Flags::SLOW));
}

/// Three slow intervals in a row restart the typical interval, which then
/// warms up at the new rate.
#[test]
fn typical_restarts_after_three_slow_intervals() {
    let mut typical = Typical::default();
    for _ in 0..10 {
        typical.observe(ms(16.7));
    }
    for _ in 0..3 {
        typical.observe(ms(40.0));
    }
    assert_eq!(typical.get(), None);
    for _ in 0..8 {
        typical.observe(ms(33.3));
    }
    assert!(typical.get().unwrap().abs_diff(ms(33.3)) < ms(0.01));
}

/// When every `dt` covers its interval, game time keeps up with wall time.
#[test]
fn exact_dt_keeps_game_time_with_wall_time() {
    let (ratio, unclamped, clamped) = game_time_ratios(&redraws(&[16.7; 30])).unwrap();
    assert!((ratio - 1.0).abs() < 1e-6);
    assert!((unclamped - 1.0).abs() < 1e-6);
    assert_eq!(clamped, Duration::ZERO);
}

/// Percentiles are by nearest rank, and an empty list has none.
#[test]
fn percentile_by_nearest_rank() {
    let values = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    assert_eq!(percentile(&values, 0.5), Some(5));
    assert_eq!(percentile(&values, 0.99), Some(10));
    assert_eq!(percentile(&values, 0.01), Some(1));
    assert_eq!(percentile::<u32>(&[], 0.5), None);
}

/// The summary copes with a run that recorded nothing.
#[test]
fn summary_of_nothing() {
    let lines = summarise(&[], &[]);
    assert!(lines.iter().any(|line| line == "runs: 0 (0 redraws, 0 fallback ticks, 0 draws alone)"));
}
