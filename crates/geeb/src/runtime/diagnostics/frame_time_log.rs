//! Logging [`PerfMon`]'s average frame time at a set interval, so a run can
//! report its frame times without the cart doing anything.
//!
//! The interval is read once at startup, in seconds, from
//! `GEEB_FRAME_TIME_LOG` on native and `?geeb_frame_time_log=` on web. Only
//! redraws that acquire count, as for `PerfMon` itself, so nothing is logged
//! while nothing draws.

use crate::{
    runtime::perfmon::PerfMon,
    time::{Duration, Timestamp},
};

/// Where the interval is read from: an environment variable on native, and
/// a URL query parameter on web.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
const SOURCE: &str = "GEEB_FRAME_TIME_LOG";
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
const SOURCE: &str = "geeb_frame_time_log";

/// Logs the average frame time every `interval`.
pub(crate) struct FrameTimeLog {
    /// How often to log.
    interval: Duration,

    /// When the next line is due, or `None` before the first redraw.
    next: Option<Timestamp>,
}

impl FrameTimeLog {
    /// Returns the log requested at startup, or `None` if none was, or with a
    /// warning if the value isn't a positive, finite number of seconds.
    pub(crate) fn requested() -> Option<Self> {
        let raw = crate::logger::requested(SOURCE)?;
        let Some(interval) = parse_seconds(&raw) else {
            log::warn!("Ignoring {SOURCE}={raw}: not a positive number of seconds");
            return None;
        };
        log::info!("Logging the average frame time every {interval:?} ({SOURCE}={raw})");
        Some(Self { interval, next: None })
    }

    /// Records a redraw at `at`, and logs `perf_mon`'s average if a line is
    /// due. The first line is due one interval after the first redraw, and
    /// each after that one interval after the last, so an idle stretch logs
    /// once when drawing resumes rather than catching up.
    pub(crate) fn redraw(&mut self, at: Timestamp, perf_mon: &PerfMon) {
        if !self.take_due(at) {
            return;
        }
        match perf_mon.average_frame_time() {
            Some(average) => {
                let millis = average.as_secs_f64() * 1000.0;
                log::info!("Average frame time: {millis:.2} ms ({:.1} fps)", 1000.0 / millis);
            }
            None => log::info!("Average frame time: not enough frames yet"),
        }
    }

    /// Returns whether a line is due at a redraw at `at`, and if so, makes
    /// the next one due one interval later.
    fn take_due(&mut self, at: Timestamp) -> bool {
        let next = *self.next.get_or_insert(at.after(self.interval));
        if at < next {
            return false;
        }
        self.next = Some(at.after(self.interval));
        true
    }
}

/// Returns `raw` as a duration in seconds, or `None` if it isn't a positive,
/// finite number.
fn parse_seconds(raw: &str) -> Option<Duration> {
    let seconds: f64 = raw.trim().parse().ok()?;
    (seconds > 0.0).then(|| Duration::try_from_secs_f64(seconds).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_parse_to_their_duration() {
        assert_eq!(parse_seconds("2"), Some(Duration::from_secs(2)));
        assert_eq!(parse_seconds(" 0.25 "), Some(Duration::from_millis(250)));
    }

    #[test]
    fn anything_but_a_positive_finite_number_is_rejected() {
        for raw in ["0", "-1", "inf", "NaN", "soon", ""] {
            assert_eq!(parse_seconds(raw), None, "{raw:?}");
        }
    }

    /// A log every second, and the time of its first redraw.
    fn log() -> (FrameTimeLog, Timestamp) {
        (FrameTimeLog { interval: Duration::from_secs(1), next: None }, Timestamp::now_fallback())
    }

    #[test]
    fn the_first_line_is_one_interval_after_the_first_redraw() {
        let (mut log, start) = log();
        assert!(!log.take_due(start));
        assert!(!log.take_due(start.after(Duration::from_millis(999))));
        assert!(log.take_due(start.after(Duration::from_secs(1))));
    }

    #[test]
    fn each_line_is_one_interval_after_the_last() {
        let (mut log, start) = log();
        log.take_due(start);
        assert!(log.take_due(start.after(Duration::from_millis(1100))));
        assert!(!log.take_due(start.after(Duration::from_millis(2000))), "counted from the line, not the start");
        assert!(log.take_due(start.after(Duration::from_millis(2100))));
    }

    #[test]
    fn an_idle_stretch_logs_once_rather_than_catching_up() {
        let (mut log, start) = log();
        log.take_due(start);
        assert!(log.take_due(start.after(Duration::from_secs(10))));
        assert!(!log.take_due(start.after(Duration::from_millis(10_016))));
        assert!(!log.take_due(start.after(Duration::from_millis(10_999))));
        assert!(log.take_due(start.after(Duration::from_secs(11))));
    }
}
