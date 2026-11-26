//! Tick timing: which runs tick, each tick's `dt`, and when the fallback
//! tick is due.

use crate::time::{Instant, Duration};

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
    last_tick: Instant,

    /// When the last run started, whether or not it ticked. The fallback
    /// tick is due `max_dt` after it.
    last_run:  Instant,

    /// The shortest interval between ticks. A run that starts sooner after
    /// the last tick doesn't tick, so `dt` is never below this.
    min_dt:    Duration,

    /// The largest `dt`, and the fallback tick's interval. Never below
    /// `min_dt`.
    max_dt:    Duration,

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
        Self {
            last_tick: Instant::now(),
            last_run:  Instant::now(),
            min_dt,
            max_dt: max_dt.max(min_dt),
            undrawn_tick: false,
        }
    }

}

impl TickClock {

    /// Starts a run now, and returns its `dt` if it ticks.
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
    pub(crate) fn begin_run(&mut self, draws: bool) -> Option<Duration> {
        self.begin_run_at(Instant::now(), draws)
    }

    /// Measures the next `dt` and the fallback deadline from now, for
    /// example once the cart is initialised.
    ///
    /// Whether a tick is undrawn is left as it is: a reset doesn't draw it,
    /// so the next drawing run still should.
    pub(crate) fn reset(&mut self) {
        self.reset_at(Instant::now());
    }

    /// Returns whether no run has started for `max_dt`, so the fallback tick
    /// is due.
    #[must_use]
    pub(crate) fn tick_due(&self) -> bool {
        self.tick_due_by(Instant::now())
    }

    /// Returns when the fallback tick is due if no run starts before then:
    /// `max_dt` after the last run.
    #[must_use]
    pub(crate) fn deadline(&self) -> Instant {
        self.last_run + self.max_dt
    }

}

impl TickClock {

    /// [`begin_run`](Self::begin_run), with the clock read by the caller.
    #[must_use]
    fn begin_run_at(&mut self, at: Instant, draws: bool) -> Option<Duration> {
        self.last_run = at;
        if self.undrawn_tick && draws {
            self.undrawn_tick = false;
            return None;
        }

        let elapsed = self.last_run.saturating_duration_since(self.last_tick);
        if elapsed >= self.min_dt {
            self.undrawn_tick = !draws;
            self.last_tick = self.last_run;
            Some(elapsed.min(self.max_dt))
        } else {
            None
        }
    }

    /// [`reset`](Self::reset), with the clock read by the caller.
    const fn reset_at(&mut self, at: Instant) {
        self.last_tick = at;
        self.last_run  = at;
    }

    /// [`tick_due`](Self::tick_due), with the clock read by the caller.
    #[must_use]
    fn tick_due_by(&self, at: Instant) -> bool {
        at >= self.deadline()
    }

}
