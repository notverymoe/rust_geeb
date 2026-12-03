//! Tests for the replay of GEEB's average, with runs at whole milliseconds
//! and GEEB's reported averages worked out by hand for a one-second window.

use super::*;
use crate::sample::{Present, RunKind, Timing};

/// Returns `n` milliseconds.
const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A redraw that acquired at `at`, whose previous present was called at
/// `present` and took no time, during which GEEB reported `average`.
fn redraw(at: u64, present: Option<u64>, average: Option<Duration>) -> Sample {
    Sample {
        kind: RunKind::Redraw,
        entry: ms(at),
        dt: Some(ms(16)),
        timing: Some(Timing {
            redraw_requested: ms(at),
            acquired: ms(at),
            present: present.map(|called| Present { called: ms(called), took: Duration::ZERO }),
        }),
        cart: Duration::ZERO,
        event: None,
        timeline: None,
        raf: None,
        average,
    }
}

/// A fallback tick at `at`, during which GEEB reported `average`.
fn tick(at: u64, average: Option<Duration>) -> Sample {
    Sample { kind: RunKind::Tick, timing: None, ..redraw(at, None, average) }
}

/// Redraws every 16 ms from 0 to 1008, each presenting 1 ms after its
/// acquire. GEEB has no average until 1008 puts the first a full second back.
fn steady() -> Vec<Sample> {
    (0_u64..=1008)
        .step_by(16)
        .map(|at| {
            let present = at.checked_sub(15);
            redraw(at, present, (at >= 1008).then_some(ms(16)))
        })
        .collect()
}

#[test]
fn steady_frames_agree_with_the_replay() {
    let lines = summarise(&steady());
    assert!(lines[0].contains("64 of 64 runs agree"), "{lines:?}");
    assert_eq!(lines.len(), 2);
}

/// A fallback tick 1 ms after the last present follows a hitch and keeps the
/// window. One 199 ms after it is idle, and empties it.
#[test]
fn hitch_tick_keeps_the_window_and_idle_tick_empties_it() {
    let mut samples = steady();
    samples.push(tick(1010, Some(ms(16))));
    // 1070 drops 0 to 48 and keeps 64 as the window's start: 1006 ms over 60
    // intervals.
    samples.push(redraw(1070, Some(1009), Some(ms(1006) / 60)));
    samples.push(tick(1270, None));
    samples.push(redraw(1300, Some(1071), None));

    let lines = summarise(&samples);
    assert!(lines[0].contains("68 of 68 runs agree"), "{lines:?}");
    assert!(lines[1].contains("1 emptied it") && lines[1].contains("1 kept it"), "{lines:?}");
    assert!(lines[1].contains("shortest gap from the last present 199.000 ms"), "{lines:?}");
}

/// A run whose reported average differs from the replay's is listed.
#[test]
fn disagreement_is_listed() {
    let mut samples = steady();
    samples[63].average = Some(ms(17));
    let lines = summarise(&samples);
    assert!(lines[0].contains("63 of 64 runs agree"), "{lines:?}");
    assert!(lines[2].contains("differs at run 63"), "{lines:?}");
}
