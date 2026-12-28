//! Frame-time statistics for carts: [`PerfMon`], the average frame time over
//! a sliding window of recently presented frames.

use std::{cell::Cell, collections::VecDeque};

use crate::time::{Duration, Timestamp};

/// Frame-time statistics over a sliding window of recent frames.
///
/// Read it through [`CartCtx::perf_mon`](crate::CartCtx::perf_mon), in every
/// build. It only reports: nothing in GEEB's loop, and nothing about `dt`,
/// depends on it.
///
/// Each redraw that acquires a surface texture records its time, on the same
/// clock as `dt`: just after the acquire on native, and the document timeline
/// on web. It's recorded before the cart runs, so `tick` and `draw` see an
/// average that includes the current frame. Redraws that only draw count too;
/// fallback ticks don't.
///
/// The window holds the intervals that ended within
/// [`TimingSettings::period_frame_time_avg`](crate::config::TimingSettings::period_frame_time_avg)
/// of the latest frame. The interval that crosses the window's start counts
/// whole, so a hitch longer than the period still shows, as the only interval.
///
/// A fallback tick at least a period after the last present means nothing was
/// drawing, such as in a hidden window or tab. It empties the window, and the
/// average is `None` until a full period has passed again. A gap that long
/// would fill the window on its own, so the window couldn't tell it from a
/// hitch anyway. A fallback tick sooner than that follows a hitch or a slow
/// frame, and leaves the window as it is: below about `1 / max_dt` frames per
/// second a fallback tick runs between most frames, so a shorter limit would
/// take slow drawing for idling.
#[derive(Debug)]
pub struct PerfMon {
    /// How far back the window reaches from the latest frame.
    period: Duration,

    /// The frames' times, oldest first. The first can be more than `period`
    /// before the last: it starts the interval that crosses into the window.
    samples: VecDeque<Timestamp>,

    /// The average, computed on first read and cleared by every change.
    average: Cell<Option<Duration>>,

    /// Whether the window has spanned a full period since it was last
    /// emptied.
    filled: bool,
}

impl PerfMon {
    /// Returns the average time between frames over the window: the time
    /// from its first frame to its last, over the number of intervals between
    /// them.
    ///
    /// Returns `None` until the window has spanned a full period, both at
    /// startup and after an idle stretch empties it. Frames per second is the
    /// reciprocal.
    #[must_use]
    pub fn average_frame_time(&self) -> Option<Duration> {
        if self.filled
            && self.average.get().is_none()
            && self.samples.len() >= 2
            && let (Some(front), Some(back)) = (self.samples.front(), self.samples.back())
        {
            let total = back.since(*front);
            let denom = self.samples.len() as u32 - 1;
            self.average.set(Some(total / denom));
        }
        self.average.get()
    }
}

impl PerfMon {
    /// Creates an empty monitor whose window reaches `period` back from the
    /// latest frame.
    pub(crate) const fn new(period: Duration) -> Self {
        Self { period, samples: VecDeque::new(), average: Cell::new(None), filled: false }
    }

    /// Records a frame at `sample`, after dropping the frames that fall out
    /// of the window.
    pub(crate) fn push_sample(&mut self, sample: Timestamp) {
        self.remove_old_samples(sample);
        self.average.set(None);
        self.samples.push_back(sample);
    }

    /// Notes a fallback tick at `at`, and empties the window if nothing was
    /// presented before it, or nothing has been for long enough to count as
    /// idling.
    ///
    /// The limit is the period, raised to two `max_dt`s if it's shorter. The
    /// first fallback tick after a present comes just under `max_dt` after
    /// it, plus however late the event loop wakes, so a limit of a single
    /// `max_dt` would race it.
    pub(crate) fn note_fallback_tick(&mut self, at: Timestamp, last_present: Option<Timestamp>, max_dt: Duration) {
        let idle_after = self.period.max(max_dt * 2);
        if last_present.is_none_or(|present| at.since(present) >= idle_after) {
            self.reset();
        }
    }
}

impl PerfMon {
    /// Empties the window, after an idle stretch. The average is `None` until
    /// a full period has passed again.
    fn reset(&mut self) {
        self.samples.clear();
        self.average.set(None);
        self.filled = false;
    }
}

impl PerfMon {
    /// Drops the frames at least a period before `latest`, except the last of
    /// them, which starts the interval that crosses into the window.
    ///
    /// The window is marked filled as soon as any frame is a full period old,
    /// since it then spans the whole period.
    fn remove_old_samples(&mut self, latest: Timestamp) {
        let old_cnt = self.samples.partition_point(|&s| latest.since(s) >= self.period);
        if old_cnt > 1 {
            self.samples.drain(..old_cnt - 1);
        }
        if old_cnt > 0 {
            self.filled = true;
        }
    }
}

#[cfg(test)]
mod tests {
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

    /// The default `max_dt`.
    const MAX_DT: Duration = Duration::from_millis(53);

    /// Steady 55 ms frames, slower than `max_dt`, with a fallback tick 53 ms
    /// after each one, keep their average rather than reading as idle.
    #[test]
    fn fallback_ticks_between_slow_frames_keep_the_average() {
        let (mut monitor, start) = monitor();
        for at in (0..=1100).step_by(55) {
            let present = start.after(ms(at));
            monitor.push_sample(present);
            monitor.note_fallback_tick(present.after(MAX_DT), Some(present), MAX_DT);
        }
        assert_eq!(monitor.average_frame_time(), Some(ms(55)));
    }

    /// A fallback tick just short of a period after the last present follows
    /// a hitch, and leaves the window as it is.
    #[test]
    fn fallback_tick_within_a_period_keeps_the_window() {
        let (mut monitor, start) = monitor();
        push_every(&mut monitor, start, 0, 1008, 16);
        monitor.note_fallback_tick(start.after(ms(2007)), Some(start.after(ms(1008))), MAX_DT);
        assert_eq!(monitor.average_frame_time(), Some(ms(16)));
    }

    /// A fallback tick a full period after the last present means nothing was
    /// drawing, and empties the window.
    #[test]
    fn fallback_tick_a_period_after_the_last_present_empties_the_window() {
        let (mut monitor, start) = monitor();
        push_every(&mut monitor, start, 0, 1008, 16);
        monitor.note_fallback_tick(start.after(ms(2008)), Some(start.after(ms(1008))), MAX_DT);
        assert_eq!(monitor.average_frame_time(), None);
    }

    /// A fallback tick before anything was presented empties the window.
    #[test]
    fn fallback_tick_before_any_present_empties_the_window() {
        let (mut monitor, start) = monitor();
        push_every(&mut monitor, start, 0, 1008, 16);
        monitor.note_fallback_tick(start.after(ms(1010)), None, MAX_DT);
        assert_eq!(monitor.average_frame_time(), None);
    }

    /// A period shorter than two `max_dt`s is raised to them for the idle
    /// limit, so the fallback tick after a slow frame doesn't empty a short
    /// window.
    #[test]
    fn idle_limit_is_at_least_two_max_dts() {
        let mut monitor = PerfMon::new(ms(100));
        let start = Timestamp::now_fallback();
        push_every(&mut monitor, start, 0, 200, 50);
        let present = start.after(ms(200));

        monitor.note_fallback_tick(present.after(ms(105)), Some(present), MAX_DT);
        assert_eq!(monitor.average_frame_time(), Some(ms(50)));

        monitor.note_fallback_tick(present.after(ms(106)), Some(present), MAX_DT);
        assert_eq!(monitor.average_frame_time(), None);
    }
}
