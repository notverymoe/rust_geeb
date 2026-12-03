//! Frame-time statistics for carts: [`PerfMon`], the average frame time over
//! a sliding window of recently presented frames.

use std::{cell::Cell, collections::VecDeque};

use crate::time::{Duration, Timestamp};

#[cfg(test)]
mod tests;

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
/// [`CartConfig::period_frame_time_avg`](crate::config::CartConfig::period_frame_time_avg)
/// of the latest frame. The interval that crosses the window's start counts
/// whole, so a hitch longer than the period still shows, as the only interval.
///
/// A fallback tick at least half of `max_dt` after the last present means
/// nothing was drawing, such as in a hidden window or tab. It empties the
/// window, and the average is `None` until a full period has passed again. A
/// fallback tick sooner than that follows a hitch, and leaves the window as it
/// is.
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

    /// Empties the window, after an idle stretch. The average is `None` until
    /// a full period has passed again.
    pub(crate) fn reset(&mut self) {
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
