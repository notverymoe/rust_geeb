//! Tests for [`TickClock`], through the `_at` methods so every run's time is
//! exact.
//!
//! Each test starts from a clock reset at `start`, with a `min_dt` of 1 ms
//! and a `max_dt` of 50 ms. Times are offsets from `start`, so every `dt` is
//! compared exactly.

use super::*;

const MIN_DT: Duration = Duration::from_millis(1);
const MAX_DT: Duration = Duration::from_millis(50);

/// Returns a clock reset at the returned instant.
fn clock() -> (TickClock, Timestamp) {
    let mut clock = TickClock::new(MIN_DT, MAX_DT);
    let start = Timestamp::now_fallback();
    clock.reset_at(start);
    (clock, start)
}

/// Returns `n` milliseconds.
const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Returns `n` microseconds.
const fn us(n: u64) -> Duration {
    Duration::from_micros(n)
}

#[test]
fn first_drawing_run_ticks_from_the_reset() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(ms(16)), true), Some(ms(16)));
    assert!(!clock.undrawn_tick);
}

#[test]
fn drawing_runs_measure_dt_from_the_previous_tick() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(ms(16)), true), Some(ms(16)));
    assert_eq!(clock.begin_run_at(start.after(ms(33)), true), Some(ms(17)));
}

#[test]
fn non_drawing_run_ticks_and_marks_the_tick_undrawn() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(ms(50)), false), Some(ms(50)));
    assert!(clock.undrawn_tick);
}

#[test]
fn drawing_run_after_an_undrawn_tick_only_draws() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(50)), false);

    assert_eq!(clock.begin_run_at(start.after(ms(55)), true), None);
    assert!(!clock.undrawn_tick);
    assert_eq!(clock.last_tick, start.after(ms(50)));
}

#[test]
fn drawing_run_after_drawing_an_undrawn_tick_measures_from_that_tick() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(50)), false);
    let _ = clock.begin_run_at(start.after(ms(55)), true);

    assert_eq!(clock.begin_run_at(start.after(ms(71)), true), Some(ms(21)));
}

#[test]
fn repeated_non_drawing_ticks_stay_undrawn_until_a_drawing_run() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(ms(50)), false), Some(ms(50)));
    assert_eq!(clock.begin_run_at(start.after(ms(100)), false), Some(ms(50)));
    assert!(clock.undrawn_tick);

    assert_eq!(clock.begin_run_at(start.after(ms(105)), true), None);
    assert!(!clock.undrawn_tick);
}

#[test]
fn dt_is_clamped_to_max_dt() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(Duration::from_secs(3)), true), Some(MAX_DT));
}

#[test]
fn run_exactly_min_dt_after_the_last_tick_ticks() {
    let (mut clock, start) = clock();
    assert_eq!(clock.begin_run_at(start.after(MIN_DT), true), Some(MIN_DT));
}

#[test]
fn drawing_run_within_min_dt_only_draws_and_the_next_tick_covers_it() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(16)), true);

    assert_eq!(clock.begin_run_at(start.after(ms(16)).after(us(400)), true), None);
    assert_eq!(clock.last_tick, start.after(ms(16)));
    assert_eq!(clock.begin_run_at(start.after(ms(32)), true), Some(ms(16)));
}

#[test]
fn non_drawing_run_within_min_dt_neither_ticks_nor_marks_a_tick_undrawn() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(16)), true);

    assert_eq!(clock.begin_run_at(start.after(ms(16)).after(us(400)), false), None);
    assert!(!clock.undrawn_tick);
    assert_eq!(clock.begin_run_at(start.after(ms(32)), true), Some(ms(16)));
}

#[test]
fn fallback_tick_is_due_max_dt_after_the_last_run_and_not_before() {
    let (clock, start) = clock();
    assert_eq!(clock.deadline(), start.after(MAX_DT));
    assert!(!clock.tick_due_by(start.after(ms(49)).after(us(999))));
    assert!(clock.tick_due_by(start.after(MAX_DT)));
}

#[test]
fn every_kind_of_run_moves_the_deadline() {
    let (mut clock, start) = clock();

    // A drawing run that ticks.
    let _ = clock.begin_run_at(start.after(ms(16)), true);
    assert_eq!(clock.deadline(), start.after(ms(16)).after(MAX_DT));

    // A drawing run that coalesces.
    let _ = clock.begin_run_at(start.after(ms(16)).after(us(400)), true);
    assert_eq!(clock.deadline(), start.after(ms(16)).after(us(400)).after(MAX_DT));

    // A non-drawing run that ticks.
    let _ = clock.begin_run_at(start.after(ms(80)), false);
    assert_eq!(clock.deadline(), start.after(ms(80)).after(MAX_DT));
}

#[test]
fn draw_only_run_moves_the_deadline_but_not_where_dt_is_measured_from() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(50)), false);
    let _ = clock.begin_run_at(start.after(ms(95)), true);

    assert_eq!(clock.deadline(), start.after(ms(95)).after(MAX_DT));
    assert_eq!(clock.last_tick, start.after(ms(50)));
}

#[test]
fn drawing_run_after_a_late_draw_only_run_is_clamped_to_max_dt() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(50)), false);
    let _ = clock.begin_run_at(start.after(ms(95)), true);

    // 62 ms since the tick, clamped.
    assert_eq!(clock.begin_run_at(start.after(ms(112)), true), Some(MAX_DT));
}

#[test]
fn fallback_tick_on_its_deadline_gets_max_dt() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(16)), true);

    let due = clock.deadline();
    assert!(clock.tick_due_by(due));
    assert_eq!(clock.begin_run_at(due, false), Some(MAX_DT));
}

/// On web a redraw is stamped with its frame's start, which can come before
/// a fallback tick that ran ahead of the redraw's callback. The run is
/// treated as starting at the tick: the deadline doesn't move back, and the
/// next tick still measures from the fallback tick.
#[test]
fn run_before_the_last_run_is_treated_as_at_it() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(50)), false);

    assert_eq!(clock.begin_run_at(start.after(ms(45)), true), None);
    assert_eq!(clock.deadline(), start.after(ms(50)).after(MAX_DT));
    assert_eq!(clock.begin_run_at(start.after(ms(66)), true), Some(ms(16)));
}

#[test]
fn reset_measures_dt_and_the_deadline_from_the_reset() {
    let (mut clock, start) = clock();
    let _ = clock.begin_run_at(start.after(ms(16)), true);

    let later = start.after(Duration::from_secs(5));
    clock.reset_at(later);
    assert_eq!(clock.deadline(), later.after(MAX_DT));
    assert_eq!(clock.begin_run_at(later.after(ms(16)), true), Some(ms(16)));
}

#[test]
fn max_dt_below_min_dt_is_raised_to_it() {
    let mut clock = TickClock::new(ms(10), ms(5));
    let start = Timestamp::now_fallback();
    clock.reset_at(start);

    assert_eq!(clock.max_dt, ms(10));
    assert_eq!(clock.deadline(), start.after(ms(10)));
    assert_eq!(clock.begin_run_at(start.after(Duration::from_secs(1)), true), Some(ms(10)));
}
