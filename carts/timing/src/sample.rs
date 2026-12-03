//! One recorded run, and the samples file the replay reads.
//!
//! Every time is a [`Duration`] since the cart's init, so the samples don't
//! depend on how the platform's clock counts. The web columns are kept as
//! the browser's own milliseconds, because they come from a different clock
//! reading (see [`platform`](crate::platform)).

use std::fmt::Write as _;

use geeb::time::Duration;

use crate::{analysis::Derived, disrupt::Event};

/// Which of the cart's callbacks one run called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunKind {
    /// `tick` then `draw`.
    Redraw,

    /// `tick` alone: the fallback tick.
    Tick,

    /// `draw` alone: a redraw after a fallback tick, or one that started
    /// within `min_dt` of the last tick.
    Draw,
}

/// The previous frame's present, as GEEB timed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Present {
    /// When `present` was called.
    pub(crate) called: Duration,

    /// How long it took.
    pub(crate) took: Duration,
}

/// GEEB's readings for a run that acquired a surface texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timing {
    /// When GEEB received `RedrawRequested`.
    pub(crate) redraw_requested: Duration,

    /// When the acquire returned. On native it's also GEEB's tick time; on
    /// web `dt` comes from the document timeline.
    pub(crate) acquired: Duration,

    /// The previous frame's present, or `None` if no frame has presented yet.
    pub(crate) present: Option<Present>,
}

/// One run, as the cart recorded it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Sample {
    /// Which callbacks it called.
    pub(crate) kind: RunKind,

    /// When its first callback started, by the cart's clock.
    pub(crate) entry: Duration,

    /// The `dt` GEEB passed to `tick`, or `None` if it didn't tick.
    pub(crate) dt: Option<Duration>,

    /// GEEB's readings, or `None` on the fallback tick.
    pub(crate) timing: Option<Timing>,

    /// How long the cart's own callbacks took, busy-waits included.
    pub(crate) cart: Duration,

    /// The disruption it carried, if any.
    pub(crate) event: Option<Event>,

    /// Web only: `document.timeline.currentTime` during the run, in
    /// milliseconds.
    pub(crate) timeline: Option<f64>,

    /// Web only: the timestamp the cart's `requestAnimationFrame` callback
    /// received for this frame, in milliseconds.
    pub(crate) raf: Option<f64>,

    /// GEEB's average frame time during the run, from `PerfMon`, or `None`
    /// while it has none.
    pub(crate) average: Option<Duration>,
}

impl Sample {
    /// Returns how long the loop waited before this run: from the previous
    /// present call to this acquire's return, which covers a block in
    /// acquire, in present, and in the event loop before `RedrawRequested`.
    pub(crate) fn wait(&self) -> Option<Duration> {
        let timing = self.timing?;
        let present = timing.present?;
        Some(timing.acquired.saturating_sub(present.called))
    }
}

/// The samples file's header row. The columns are described in the crate's
/// documentation.
pub(crate) const COLUMNS: &str = "run,kind,entry_us,dt_us,redraw_requested_us,acquired_us,present_called_us,present_took_us,\
interval_us,wait_us,cart_us,event,timeline_ms,raf_ms,typical_us,late_us,flags,average_us";

/// Writes the samples file: the `header` pairs as `#` lines, the header row,
/// then one row per sample, with its derived values beside it.
pub(crate) fn to_csv(header: &[(&str, String)], samples: &[Sample], derived: &[Derived]) -> String {
    let mut csv = String::with_capacity(256 + samples.len() * 128);
    for (key, value) in header {
        let _ = writeln!(csv, "# {key}: {value}");
    }
    csv.push_str(COLUMNS);
    csv.push('\n');

    for (run, (sample, derived)) in samples.iter().zip(derived).enumerate() {
        let timing = sample.timing;
        let present = timing.and_then(|timing| timing.present);
        let _ = writeln!(
            csv,
            "{run},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            sample.kind,
            micros(Some(sample.entry)),
            micros(sample.dt),
            micros(timing.map(|timing| timing.redraw_requested)),
            micros(timing.map(|timing| timing.acquired)),
            micros(present.map(|present| present.called)),
            micros(present.map(|present| present.took)),
            micros(derived.interval),
            micros(sample.wait()),
            micros(Some(sample.cart)),
            sample.event.map_or_default(Event::label),
            millis(sample.timeline),
            millis(sample.raf),
            micros(derived.typical),
            micros(Some(derived.late)),
            derived.flags,
            micros(sample.average),
        );
    }
    csv
}

/// Formats a duration as whole microseconds, or nothing.
fn micros(duration: Option<Duration>) -> String {
    duration.map_or_default(|duration| duration.as_micros().to_string())
}

/// Formats a browser time in milliseconds to the microsecond, or nothing.
fn millis(value: Option<f64>) -> String {
    value.map_or_default(|value| format!("{value:.3}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One row per sample after the header, with empty cells for values that
    /// don't apply: a fallback tick has no acquire, present or interval.
    #[test]
    fn csv_has_a_row_per_sample_with_empty_cells() {
        let tick = Sample {
            kind: RunKind::Tick,
            entry: Duration::from_millis(5),
            dt: Some(Duration::from_millis(50)),
            timing: None,
            cart: Duration::from_micros(20),
            event: None,
            timeline: None,
            raf: None,
            average: Some(Duration::from_micros(16_667)),
        };
        let csv = to_csv(&[("label", "test".to_owned())], &[tick, tick], &[Derived::default(); 2]);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines,
            [
                "# label: test",
                COLUMNS,
                "0,Tick,5000,50000,,,,,,,20,,,,,0,,16667",
                "1,Tick,5000,50000,,,,,,,20,,,,,0,,16667",
            ]
        );
    }
}
