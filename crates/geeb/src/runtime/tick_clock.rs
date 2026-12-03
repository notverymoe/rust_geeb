//! Tick timing: which runs tick, each tick's `dt`, and when the fallback
//! tick is due.

use crate::time::{Duration, Timestamp};

#[cfg(test)]
mod tests;

/// Decides which runs tick, times the ticks, and schedules the fallback tick
/// for when runs stop arriving.
///
/// A run is one pass of the loop that reaches the cart: a redraw that
/// acquired a surface texture (it draws), or the fallback tick (it doesn't).
/// Only runs that tick start a new `dt` interval, so `dt` always covers the
/// time since the previous tick. Every run, ticking or not, moves the
/// fallback deadline, so the fallback tick only runs once no run at all has
/// arrived for `max_dt`. That keeps `tick` running with no surface, and in
/// hidden windows and tabs, without overlapping live redraws.
pub(crate) struct TickClock {
    /// When the last tick started. `dt` is measured from here.
    last_tick: Timestamp,

    /// When the last run started, whether or not it ticked. The fallback
    /// tick is due `max_dt` after it.
    last_run: Timestamp,

    /// The shortest interval between ticks. A run that starts sooner after
    /// the last tick doesn't tick, so `dt` is never below this.
    min_dt: Duration,

    /// The largest `dt`, and the fallback tick's interval. Never below
    /// `min_dt`.
    max_dt: Duration,

    /// Whether a tick has run that no run has drawn yet. The next drawing
    /// run draws it instead of ticking again.
    undrawn_tick: bool,
}

impl TickClock {
    /// Creates a clock whose last tick and last run are now.
    ///
    /// `max_dt` is raised to `min_dt` if it's smaller.
    #[must_use]
    pub(crate) fn new(min_dt: Duration, max_dt: Duration) -> Self {
        let initial = Timestamp::now_fallback();
        Self { last_tick: initial, last_run: initial, min_dt, max_dt: max_dt.max(min_dt), undrawn_tick: false }
    }
}

impl TickClock {
    /// Starts a run at `at`, and returns its `dt` if it ticks.
    ///
    /// A run earlier than the last run is treated as starting at the last
    /// run, so the clock never goes backwards. On web, a redraw's time is the
    /// start of its frame, which can come just before a fallback tick that
    /// ran ahead of the redraw's callback.
    ///
    /// `draws` is whether the run acquired a surface texture, so `draw`
    /// follows. The run ticks unless one of these holds:
    ///
    /// - It draws, and the last tick hasn't been drawn yet because it was a
    ///   fallback tick. The run draws that tick's update instead of running
    ///   another.
    /// - Less than `min_dt` has passed since the last tick. The run only
    ///   draws, or does nothing if it can't draw, and the next tick's `dt`
    ///   covers the skipped time.
    ///
    /// `dt` is the time since the last tick, clamped to `max_dt`, and never
    /// below `min_dt`. A tick that doesn't draw marks itself undrawn.
    #[must_use]
    pub(crate) fn begin_run_at(&mut self, at: Timestamp, draws: bool) -> Option<Duration> {
        self.last_run = at.max(self.last_run);
        if self.undrawn_tick && draws {
            self.undrawn_tick = false;
            return None;
        }

        let elapsed = self.last_run.since(self.last_tick);
        if elapsed >= self.min_dt {
            self.undrawn_tick = !draws;
            self.last_tick = self.last_run;
            Some(elapsed.min(self.max_dt))
        } else {
            None
        }
    }

    /// Measures the next `dt` and the fallback deadline from `at`, for
    /// example once the cart is initialised.
    ///
    /// Whether a tick is undrawn is left as it is: a reset doesn't draw it,
    /// so the next drawing run still should.
    pub(crate) const fn reset_at(&mut self, at: Timestamp) {
        self.last_tick = at;
        self.last_run = at;
    }

    /// Returns whether no run has started for `max_dt`, so the fallback tick
    /// is due.
    #[must_use]
    pub(crate) fn tick_due(&self) -> bool {
        self.tick_due_by(Timestamp::now_fallback())
    }

    /// Returns when the fallback tick is due if no run starts before then:
    /// `max_dt` after the last run.
    #[must_use]
    pub(crate) fn deadline(&self) -> Timestamp {
        self.last_run.after(self.max_dt)
    }

    /// Returns the largest `dt`, which is also the fallback tick's interval,
    /// after raising it to `min_dt` if it was below.
    #[must_use]
    pub(crate) const fn max_dt(&self) -> Duration {
        self.max_dt
    }
}

impl TickClock {
    /// [`tick_due`](Self::tick_due), with the clock read by the caller.
    #[must_use]
    fn tick_due_by(&self, at: Timestamp) -> bool {
        at >= self.deadline()
    }
}
