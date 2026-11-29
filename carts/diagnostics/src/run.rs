//! One run as the cart sees it, and the checks every run gets.
//!
//! # Kinds of run
//!
//! Each pass of GEEB's loop that reaches the cart (a *run*) calls `tick`,
//! `draw`, or both, so the cart sees three kinds of run:
//!
//! - **Redraw:** `tick` with `drawn_tick` set, then `draw`. A redraw
//!   following a redraw.
//! - **Tick:** `tick` alone, with `drawn_tick` clear. The fallback tick.
//! - **Draw:** `draw` alone. Either a redraw following a tick, which draws
//!   that tick's update instead of running another, or a *coalesced* redraw:
//!   one that started less than [`MIN_DT`] after the last tick, so GEEB
//!   skipped its tick and the next tick's `dt` covers the time.
//!
//! GEEB acquires the surface texture before calling the cart, and a redraw
//! whose acquire is skipped runs neither callback. So the kinds alone show
//! what happened: a recovery that waited for the fallback tick instead of a
//! redraw shows up as a Tick where a Redraw was expected.
//!
//! # The checks
//!
//! - **`dt`:** every run that ticks is checked against the cart's own clock.
//!   `dt` should be the wall-clock time since the previous tick, clamped to
//!   [`MAX_DT`], and never below [`MIN_DT`]. Time that `dt` misses is game
//!   time the cart never sees.
//! - **Coalescing:** a Draw only counts as coalesced if it didn't follow a
//!   Tick and started within [`MIN_DT`] of the last tick, by the cart's clock
//!   and allowing [`DT_TOLERANCE`]. A Draw long after the last tick,
//!   following another drawing run, is a redraw GEEB should have ticked.

use geeb::time::{Duration, Instant};

use crate::{DT_TOLERANCE, MAX_DT, MIN_DT};

/// Which of the cart's callbacks one run called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunKind {
    /// `tick` then `draw`.
    Redraw,

    /// `tick` alone: the fallback tick.
    Tick,

    /// `draw` alone.
    Draw,
}

/// One run, as the cart saw it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Run {
    /// Which callbacks it called.
    pub(crate) kind: RunKind,

    /// The kind of the run before this one, or `None` for the first run.
    pub(crate) previous: Option<RunKind>,

    /// The `dt` GEEB passed to `tick`, or `None` for a run that didn't tick.
    pub(crate) dt: Option<Duration>,

    /// Wall-clock time since the previous tick started.
    pub(crate) since_tick: Duration,

    /// Wall-clock time since the previous run started.
    pub(crate) since_previous: Duration,

    /// When the run started, by the cart's clock: on entering `tick`, or
    /// `draw` for a run that didn't tick.
    pub(crate) started: Instant,
}

impl Run {
    /// Returns whether `dt` covers the wall-clock time since the previous
    /// tick, clamped to [`MAX_DT`], and lies between [`MIN_DT`] and
    /// [`MAX_DT`]. A run without a tick passes.
    pub(crate) fn dt_covers_since_tick(&self) -> bool {
        self.dt.is_none_or(|dt| {
            let expected = self.since_tick.min(MAX_DT);
            (MIN_DT..=MAX_DT).contains(&dt) && dt.abs_diff(expected) <= DT_TOLERANCE
        })
    }

    /// Returns whether this is a coalesced redraw: a Draw that didn't follow
    /// a Tick, and started within [`MIN_DT`] of the last tick, allowing for
    /// [`DT_TOLERANCE`] between GEEB's clock reading and the cart's.
    pub(crate) fn is_coalesced(&self) -> bool {
        self.kind == RunKind::Draw
            && self.previous != Some(RunKind::Tick)
            && self.since_tick < MIN_DT.saturating_add(DT_TOLERANCE)
    }

    /// Describes the run for the log: its kind, its `dt` if it ticked, and
    /// the wall-clock time since the previous tick and the previous run.
    pub(crate) fn describe(&self) -> String {
        let dt = self.dt.map_or_else(String::new, |dt| format!(", dt {}", millis(dt)));
        format!(
            "{:?}{dt}{}, {} since the last tick, {} since the last run",
            self.kind,
            if self.is_coalesced() { " (coalesced)" } else { "" },
            millis(self.since_tick),
            millis(self.since_previous),
        )
    }
}

/// Formats a duration as milliseconds with one decimal place, so runs that
/// coalesce (well under 1 ms apart) don't all read as 0 ms.
pub(crate) fn millis(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1000.0)
}
