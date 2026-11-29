//! The soak: a stretch after the script, timed by the wall clock, where
//! every run's `dt` is checked.
//!
//! Minimise and restore the window, or hide the tab, during it to see which
//! runs arrive while nothing is visible. Only notable runs are logged:
//!
//! - every Draw;
//! - every run whose `dt` misses;
//! - hitches: a Redraw following a Redraw that took more than
//!   [`HITCH_FACTOR`] times the typical redraw interval;
//! - the first Tick of each streak, then one line with the streak's length
//!   when it ends.
//!
//! Set [`SOAK_LOG_ALL`] to log every run. Browsers keep only a limited number
//! of messages while the console is closed, so logging every run at a high
//! refresh rate pushes the script's results out. The soak ends with a
//! summary line.
//!
//! The summary includes game time over wall time, from the soak's first
//! tick to its last. Runs that start within `min_dt` of the last tick don't
//! tick, and the next tick's `dt` covers the time, so it should read 1. Only
//! the `max_dt` clamp drops game time: a hidden tab, throttled to about a
//! tick a second, reads well below 1. The summary also gives the ratio with
//! the clamped time added back, which should read 1 everywhere.

use geeb::time::{Duration, Instant};

use crate::{
    HITCH_FACTOR, MAX_DT, SOAK, SOAK_LOG_ALL,
    run::{Run, RunKind, millis},
};

/// Where the soak is.
pub(crate) enum SoakState {
    /// The script hasn't finished yet.
    NotStarted,

    /// The soak is checking every run.
    Running(Soak),

    /// The soak has finished, or was skipped.
    Done,
}

impl SoakState {
    /// Returns whether the soak checks the next run: from the first run
    /// after the script until it's done, unless it's skipped.
    pub(crate) const fn is_watching(&self) -> bool {
        match self {
            Self::NotStarted => !SOAK.is_zero(),
            Self::Running(_) => true,
            Self::Done => false,
        }
    }

    /// Checks one run, starting the soak on the first run after the script,
    /// and returns whether the soak is over.
    ///
    /// When [`SOAK`] is zero, the soak is skipped and over at once.
    pub(crate) fn observe(&mut self, run: &Run) -> bool {
        if matches!(self, Self::NotStarted) {
            *self = if SOAK.is_zero() { Self::Done } else { Self::Running(Soak::start()) };
        }
        let Self::Running(soak) = self else { return true };
        if soak.observe(run) {
            *self = Self::Done;
            return true;
        }
        false
    }
}

/// What the soak has seen so far.
pub(crate) struct Soak {
    /// When the soak started.
    start: Instant,

    /// The number of Redraw runs.
    redraws: u32,

    /// The number of Tick runs.
    ticks: u32,

    /// The number of Draw runs, coalesced ones included.
    draws: u32,

    /// The number of Draw runs that were coalesced redraws.
    coalesced: u32,

    /// The longest wall-clock time between two runs.
    longest_gap: Duration,

    /// The number of ticks whose `dt` missed time since the previous tick.
    dt_misses: u32,

    /// The typical time between two Redraws in a row: a moving average that
    /// hitches don't feed. `None` until the first pair.
    typical: Option<Duration>,

    /// The number of Redraws that took more than [`HITCH_FACTOR`] times the
    /// typical interval.
    hitches: u32,

    /// The number of Ticks in a row so far, ending with the last run.
    tick_streak: u32,

    /// When the soak's first and latest ticking runs started, by the cart's
    /// clock. Game time is counted between them, so the first tick's `dt`,
    /// which covers time before the soak, is left out. `None` until the
    /// first tick.
    ticked: Option<(Instant, Instant)>,

    /// The `dt`s of every tick after the first.
    game_time: Duration,

    /// The time the `max_dt` clamp left out of those `dt`s.
    clamped: Duration,
}

impl Soak {
    /// Starts a soak now, and logs what it logs.
    fn start() -> Self {
        log::info!(
            "soak: checking every run for {SOAK:?}, logging {}",
            if SOAK_LOG_ALL { "every run" } else { "Draws, hitches, dt misses and Tick streaks" },
        );
        Self {
            start: Instant::now(),
            redraws: 0,
            ticks: 0,
            draws: 0,
            coalesced: 0,
            longest_gap: Duration::default(),
            dt_misses: 0,
            typical: None,
            hitches: 0,
            tick_streak: 0,
            ticked: None,
            game_time: Duration::default(),
            clamped: Duration::default(),
        }
    }

    /// Checks one run, logs it if it's notable, and returns whether the soak
    /// is over, in which case it has logged its summary.
    ///
    /// The soak is timed by the wall clock rather than by `dt`, so clamped
    /// ticks can't stretch it. Any kind of run is accepted.
    fn observe(&mut self, run: &Run) -> bool {
        let time_ok = self.count(run);
        let hitch = self.track_redraw_interval(run);
        self.track_tick_streak(run);

        if SOAK_LOG_ALL || !time_ok || self.is_notable(run, hitch) {
            log::info!(
                "  {} soak: {}{}{}",
                if time_ok { "ok  " } else { "FAIL" },
                run.describe(),
                if hitch { ", hitch" } else { "" },
                if time_ok { "" } else { ", dt misses time since the last tick" },
            );
        }

        if self.start.elapsed() < SOAK {
            return false;
        }
        self.end_tick_streak();
        self.log_summary();
        true
    }

    /// Counts the run by kind, notes the gap before it, checks its `dt`, and
    /// returns whether the `dt` check passed.
    fn count(&mut self, run: &Run) -> bool {
        match run.kind {
            RunKind::Redraw => self.redraws += 1,
            RunKind::Tick => self.ticks += 1,
            RunKind::Draw => self.draws += 1,
        }
        if run.is_coalesced() {
            self.coalesced += 1;
        }
        self.longest_gap = self.longest_gap.max(run.since_previous);
        if let Some(dt) = run.dt {
            self.track_game_time(run, dt);
        }

        let time_ok = run.dt_covers_since_tick();
        if !time_ok {
            self.dt_misses += 1;
        }
        time_ok
    }

    /// Adds a ticking run's `dt` to the game time, and the time the `max_dt`
    /// clamp left out of it, unless it's the soak's first tick.
    ///
    /// The clamped time comes from the cart's own clock, so it's only as
    /// exact as [`DT_TOLERANCE`](crate::DT_TOLERANCE).
    fn track_game_time(&mut self, run: &Run, dt: Duration) {
        match &mut self.ticked {
            None => self.ticked = Some((run.started, run.started)),
            Some((_, latest)) => {
                *latest = run.started;
                self.game_time += dt;
                self.clamped += run.since_tick.saturating_sub(MAX_DT);
            }
        }
    }

    /// Returns game time over wall time between the soak's first and latest
    /// ticks, without and with the clamped time added back, or `None` before
    /// two ticks have run.
    fn game_time_ratios(&self) -> Option<(f64, f64)> {
        let (first, latest) = self.ticked?;
        let wall = latest.duration_since(first).as_secs_f64();
        (wall > 0.0).then(|| (
            self.game_time.as_secs_f64() / wall,
            (self.game_time + self.clamped).as_secs_f64() / wall,
        ))
    }

    /// Updates the typical redraw interval, and returns whether the run was
    /// a hitch.
    ///
    /// Only a Redraw following a Redraw measures the interval. A hitch is one
    /// that took more than [`HITCH_FACTOR`] times the typical interval. It
    /// doesn't feed the average (weight 1/8), so a hitch can't hide the next
    /// one.
    fn track_redraw_interval(&mut self, run: &Run) -> bool {
        let back_to_back = run.kind == RunKind::Redraw && run.previous == Some(RunKind::Redraw);
        if !back_to_back {
            return false;
        }

        let hitch = self.typical.is_some_and(|typical| run.since_previous > typical * HITCH_FACTOR);
        if hitch {
            self.hitches += 1;
        } else {
            self.typical = Some(self.typical.map_or(run.since_previous, |typical| {
                typical * 7 / 8 + run.since_previous / 8
            }));
        }
        hitch
    }

    /// Counts a Tick into the current streak, or ends the streak on any
    /// other kind of run.
    fn track_tick_streak(&mut self, run: &Run) {
        if run.kind == RunKind::Tick {
            self.tick_streak += 1;
        } else {
            self.end_tick_streak();
        }
    }

    /// Logs the length of the streak of Ticks that just ended, if it was
    /// longer than one, and starts a new count.
    ///
    /// Only the streak's first Tick is logged on its own, so this line shows
    /// how long the window or tab went without redraws.
    fn end_tick_streak(&mut self) {
        if !SOAK_LOG_ALL && self.tick_streak > 1 {
            log::info!("       soak: {} Ticks in a row", self.tick_streak);
        }
        self.tick_streak = 0;
    }

    /// Returns whether a run is worth logging when not every run is: a Draw,
    /// a hitch, or the first Tick of a streak.
    const fn is_notable(&self, run: &Run, hitch: bool) -> bool {
        match run.kind {
            RunKind::Redraw => hitch,
            RunKind::Tick => self.tick_streak == 1,
            RunKind::Draw => true,
        }
    }

    /// Logs the soak's summary.
    fn log_summary(&self) {
        log::info!(
            "soak done: {} redraws, {} ticks, {} draws ({} coalesced), {} hitches, typical redraw interval {}, longest gap between runs {}, {} dt misses",
            self.redraws,
            self.ticks,
            self.draws,
            self.coalesced,
            self.hitches,
            self.typical.map_or_else(|| "unknown".to_owned(), millis),
            millis(self.longest_gap),
            self.dt_misses,
        );
        match self.game_time_ratios() {
            Some((ratio, unclamped)) => log::info!(
                "soak game time over wall time: {ratio:.4}, or {unclamped:.4} with the {} the max_dt clamp dropped added back",
                millis(self.clamped),
            ),
            None => log::info!("soak game time over wall time: unknown, fewer than two ticks"),
        }
    }
}
