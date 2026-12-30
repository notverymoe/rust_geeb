//! Checks GEEB's average frame time (`PerfMon`) against a replay of the
//! logged frames.
//!
//! The replay rebuilds GEEB's sliding window from the samples. Each run that
//! acquired adds its frame time. A fallback tick empties the window when it
//! came at least a period, and two `max_dt`s, after the last present
//! returned, or before any present, since nothing was drawing; a sooner one
//! follows a hitch or a slow frame and leaves it. The window's average after
//! each run is compared with the one GEEB reported during that run.
//!
//! A frame's time is the reading GEEB itself uses: the acquire's on native,
//! and the document timeline on web. Both sides see the same frame times, so
//! they agree exactly, window edges included. The tolerance only allows for
//! clock conversions rounding by nanoseconds.

use std::collections::VecDeque;

use geeb::time::Duration;

use crate::{AVERAGE_PERIOD, MAX_DT, sample::Sample};

/// How far GEEB's average and the replay's can differ and still agree: far
/// under any real disagreement, which is at least a fraction of a frame.
const TOLERANCE: Duration = Duration::from_micros(1);

/// How many disagreeing runs the summary lists one by one.
const LISTED: usize = 5;

/// GEEB's sliding window, rebuilt from the samples.
struct Window {
    /// How far back the window reaches from the latest frame.
    period: Duration,

    /// The frames' times, oldest first. The first can be more than `period`
    /// before the last: it starts the interval that crosses into the window.
    frames: VecDeque<Duration>,

    /// Whether the window has spanned a full period since it was last
    /// emptied.
    filled: bool,
}

impl Window {
    /// Creates an empty window reaching `period` back.
    const fn new(period: Duration) -> Self {
        Self { period, frames: VecDeque::new(), filled: false }
    }

    /// Adds a frame at `at`, after dropping the frames at least a period
    /// before it, except the last of them.
    fn push(&mut self, at: Duration) {
        let old = self.frames.partition_point(|&frame| at.saturating_sub(frame) >= self.period);
        if old > 1 {
            self.frames.drain(..old - 1);
        }
        if old > 0 {
            self.filled = true;
        }
        self.frames.push_back(at);
    }

    /// Empties the window.
    fn reset(&mut self) {
        self.frames.clear();
        self.filled = false;
    }

    /// Returns the window's span over its interval count, once it has spanned
    /// a full period.
    fn average(&self) -> Option<Duration> {
        let (Some(first), Some(last)) = (self.frames.front(), self.frames.back()) else { return None };
        let intervals = u32::try_from(self.frames.len() - 1).ok().filter(|&count| count > 0)?;
        self.filled.then(|| last.saturating_sub(*first) / intervals)
    }
}

/// Returns the time GEEB gave a run that acquired: the document timeline on
/// web, and the acquire on native. `None` for the fallback tick.
fn frame_time(sample: &Sample) -> Option<Duration> {
    let timing = sample.timing?;
    Some(sample.timeline.map_or(timing.acquired, from_millis))
}

/// Converts a timeline reading in milliseconds as GEEB does: whole
/// milliseconds, plus the fraction rounded to nanoseconds.
fn from_millis(ms: f64) -> Duration {
    Duration::from_millis(ms.trunc() as u64) + Duration::from_nanos((ms.fract() * 1.0e6).round() as u64)
}

/// When the last present before a fallback tick returned.
enum LastPresent {
    /// No drawing run follows the tick, so it can't be known.
    Unknown,

    /// Nothing had presented yet.
    Never,

    /// It returned at this time since init.
    At(Duration),
}

/// Returns when the last present before the run at `index` returned. The
/// next drawing run reports it as its previous present.
fn last_present_before(samples: &[Sample], index: usize) -> LastPresent {
    match samples[index + 1..].iter().find_map(|sample| sample.timing) {
        None => LastPresent::Unknown,
        Some(timing) => {
            timing.present.map_or(LastPresent::Never, |present| LastPresent::At(present.called + present.took))
        }
    }
}

/// What the fallback ticks did to the window.
#[derive(Default)]
struct Ticks {
    /// Ticks that emptied it: idle, or before any present.
    emptied: usize,

    /// Ticks that kept it, after a hitch.
    kept: usize,

    /// Ticks with no drawing run after them, so the last present is unknown.
    /// The replay follows GEEB's report for them.
    unknown: usize,

    /// The shortest gap from the last present among the ticks that emptied it.
    shortest_idle: Option<Duration>,

    /// The longest gap from the last present among the ticks that kept it.
    longest_hitch: Option<Duration>,
}

impl Ticks {
    /// Applies the idle rule for the fallback tick at `index` to `window`.
    fn apply(&mut self, samples: &[Sample], index: usize, window: &mut Window) {
        let sample = &samples[index];
        match last_present_before(samples, index) {
            LastPresent::Never => {
                window.reset();
                self.emptied += 1;
            }
            LastPresent::At(returned) => {
                let gap = sample.entry.saturating_sub(returned);
                if gap >= AVERAGE_PERIOD.max(MAX_DT * 2) {
                    window.reset();
                    self.emptied += 1;
                    self.shortest_idle = Some(self.shortest_idle.map_or(gap, |shortest| shortest.min(gap)));
                } else {
                    self.kept += 1;
                    self.longest_hitch = Some(self.longest_hitch.map_or(gap, |longest| longest.max(gap)));
                }
            }
            LastPresent::Unknown => {
                self.unknown += 1;
                if sample.average.is_none() {
                    window.reset();
                }
            }
        }
    }
}

/// Replays the window over the samples and compares it with GEEB's average,
/// one line per entry, for the log.
pub(crate) fn summarise(samples: &[Sample]) -> Vec<String> {
    let mut window = Window::new(AVERAGE_PERIOD);
    let mut ticks = Ticks::default();
    let (mut agreed, mut largest) = (0_usize, Duration::ZERO);
    let mut differing = Vec::new();

    for (index, sample) in samples.iter().enumerate() {
        match frame_time(sample) {
            Some(at) => window.push(at),
            None => ticks.apply(samples, index, &mut window),
        }

        let expected = window.average();
        let agrees = match (sample.average, expected) {
            (Some(reported), Some(expected)) => {
                let difference = reported.abs_diff(expected);
                largest = largest.max(difference);
                difference <= TOLERANCE
            }
            (reported, expected) => reported == expected,
        };
        if agrees {
            agreed += 1;
        } else {
            differing.push((index, expected));
        }
    }

    let mut lines = vec![
        format!(
            "PerfMon's average against a replay over {}: {agreed} of {} runs agree to within {}, the largest difference {}",
            millis(Some(AVERAGE_PERIOD)),
            samples.len(),
            millis(Some(TOLERANCE)),
            millis(Some(largest)),
        ),
        format!(
            "PerfMon and fallback ticks: {} emptied it (idle, the shortest gap from the last present {}), \
             {} kept it (after a hitch, the longest gap {}), {} unknown",
            ticks.emptied,
            millis(ticks.shortest_idle),
            ticks.kept,
            millis(ticks.longest_hitch),
            ticks.unknown,
        ),
    ];
    for &(index, expected) in differing.iter().take(LISTED) {
        let sample = &samples[index];
        lines.push(format!(
            "  differs at run {index} ({:?}, {:.2} s): GEEB {}, replay {}",
            sample.kind,
            sample.entry.as_secs_f64(),
            millis(sample.average),
            millis(expected),
        ));
    }
    if differing.len() > LISTED {
        lines.push(format!("  and {} more", differing.len() - LISTED));
    }
    lines
}

/// Formats a duration in milliseconds, to the microsecond, or `none`.
fn millis(duration: Option<Duration>) -> String {
    duration.map_or_else(|| "none".to_owned(), |duration| format!("{:.3} ms", duration.as_secs_f64() * 1000.0))
}

#[cfg(test)]
mod tests {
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

    /// Fallback ticks 1 ms and 199 ms after the last present follow a hitch and
    /// keep the window. One a full period after it is idle, and empties it.
    #[test]
    fn hitch_tick_keeps_the_window_and_idle_tick_empties_it() {
        let mut samples = steady();
        samples.push(tick(1010, Some(ms(16))));
        // 1070 drops 0 to 48 and keeps 64 as the window's start: 1006 ms over 60
        // intervals.
        samples.push(redraw(1070, Some(1009), Some(ms(1006) / 60)));
        samples.push(tick(1270, Some(ms(1006) / 60)));
        samples.push(tick(2071, None));
        samples.push(redraw(2100, Some(1071), None));

        let lines = summarise(&samples);
        assert!(lines[0].contains("69 of 69 runs agree"), "{lines:?}");
        assert!(lines[1].contains("1 emptied it") && lines[1].contains("2 kept it"), "{lines:?}");
        assert!(lines[1].contains("shortest gap from the last present 1000.000 ms"), "{lines:?}");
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
}
