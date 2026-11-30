//! The script: the steps the cart runs in order once startup is done.
//!
//! Each step performs an action, then lists the kinds of run it expects,
//! starting with the first run after the action. A diagnostic queued in one
//! run is applied once that run has presented, so it reaches the next
//! acquire, and a failed acquire leaves no run behind. The first run after
//! the action therefore already shows the effect.
//!
//! Where a step expects a Redraw, a coalesced Draw also passes (see
//! [`run`](crate::run)), because whether two redraws land within `MIN_DT`
//! depends on the platform.
//!
//! A step whose recovery can block for longer than `MAX_DT` also lists a
//! slow path: the runs expected when the fallback tick comes due during the
//! recovery and runs before the redraw. Which path a step took is chosen by
//! its first run and logged, so a recovery that has become slow stays
//! visible without failing the step.

use geeb::{
    diagnostics::{Diagnostic, SimulatedAcquire},
    time::{Duration, Instant},
    wgpu,
};

use crate::{
    MAX_DT,
    run::RunKind::{self, Draw, Redraw, Tick},
};

/// The script, run in order once startup is done.
pub(crate) const STEPS: &[Step] = &[
    // Two ordinary redraws.
    Step {
        name: "baseline",
        action: Action::None,
        expect: &[Redraw, Redraw],
        slow_expect: None,
        colour: COLOR_GREY,
        duration: Duration::from_secs(1),
    },
    // The redraw the action's run requested finds no surface and runs
    // nothing, so the fallback tick takes over.
    Step {
        name: "destroy",
        action: Action::Queue(Diagnostic::DestroySurface),
        expect: &[Tick],
        slow_expect: None,
        colour: COLOR_RED,
        duration: Duration::from_secs(1),
    },
    // Starts on one of `destroy`'s ticks. The new surface's first redraw
    // draws that tick's update without ticking again.
    Step {
        name: "create",
        action: Action::Queue(Diagnostic::CreateSurface),
        expect: &[Draw, Redraw],
        slow_expect: None,
        colour: COLOR_GREEN,
        duration: Duration::from_secs(1),
    },
    // The timed-out redraw runs nothing, and requests another redraw straight
    // away. That one ticks, covering the time since the action's run.
    Step {
        name: "timeout",
        action: Action::Queue(Diagnostic::SurfaceResult(SimulatedAcquire::Timeout)),
        expect: &[Redraw],
        slow_expect: None,
        colour: COLOR_BLUE,
        duration: Duration::from_secs(1),
    },
    // The skipped redraw runs nothing and requests nothing, so the fallback
    // tick takes over, and the redraw the tick requests only draws. The redraw
    // after that can arrive within `MIN_DT`, and coalesces.
    Step {
        name: "occluded",
        action: Action::Queue(Diagnostic::SurfaceResult(SimulatedAcquire::Occluded)),
        expect: &[Tick, Draw, Redraw],
        slow_expect: None,
        colour: COLOR_YELLOW,
        duration: Duration::from_secs(1),
    },
    // The acquire reconfigures and retries straight away, and the retry gets a
    // real texture, so the redraw runs as usual.
    Step {
        name: "outdated",
        action: Action::Queue(Diagnostic::SurfaceResult(SimulatedAcquire::Outdated)),
        expect: &[Redraw, Redraw],
        slow_expect: None,
        colour: COLOR_PURPLE,
        duration: Duration::from_secs(1),
    },
    // Like `occluded`. A real validation failure also reaches the
    // uncaptured-error handler, which is fatal, so this only covers the skip
    // itself.
    Step {
        name: "validation",
        action: Action::Queue(Diagnostic::SurfaceResult(SimulatedAcquire::Validation)),
        expect: &[Tick, Draw, Redraw],
        slow_expect: None,
        colour: COLOR_CYAN,
        duration: Duration::from_secs(1),
    },
    // The lost redraw runs nothing. The surface is recreated and a redraw
    // requested straight away, which runs on the new surface. That
    // successful acquire also clears the lost flag, so `Ending::LostTwice`
    // still needs two losses in a row.
    //
    // Recreating the surface blocks the event loop. Where that takes longer
    // than `MAX_DT` (over 50 ms on X11 under XWayland, 2026-11-29), the
    // fallback tick is due as soon as it returns and runs before the redraw,
    // which then only draws. The surface still recovers, so that passes too.
    Step {
        name: "lost",
        action: Action::Queue(Diagnostic::SurfaceResult(SimulatedAcquire::Lost)),
        expect: &[Redraw],
        slow_expect: Some(&[Tick, Draw]),
        colour: COLOR_ORANGE,
        duration: Duration::from_secs(1),
    },
    // The action's run overruns `max_dt`, so the fallback tick is due before
    // the redraw it requested. That redraw only draws, and the redraw after
    // it has to account for the time since the tick.
    Step {
        name: "stall",
        action: Action::Stall(STALL),
        expect: &[Tick, Draw, Redraw],
        slow_expect: None,
        colour: COLOR_PINK,
        duration: Duration::from_secs(1),
    },
];

/// One scenario in the script.
pub(crate) struct Step {
    /// The name used in the log.
    pub(crate) name: &'static str,

    /// What to do when the step starts.
    pub(crate) action: Action,

    /// The kinds of run expected after the action, in order. An expected
    /// Redraw also accepts a coalesced Draw.
    pub(crate) expect: &'static [RunKind],

    /// The kinds of run expected instead when the recovery blocks for
    /// longer than `MAX_DT`, so the fallback tick runs before the redraw.
    /// `None` for steps whose recovery never blocks.
    pub(crate) slow_expect: Option<&'static [RunKind]>,

    /// The colour the framebuffer is cleared to while this step runs.
    pub(crate) colour: wgpu::Color,

    /// How long the step lasts in game time, counting from when it starts.
    pub(crate) duration: Duration,
}

impl Step {
    /// Returns whether the action waits for a redraw before it starts.
    ///
    /// Starting on a redraw gives every step the same known run to count
    /// from, with a redraw already requested. `CreateSurface` is the
    /// exception: it runs after `destroy`, when only ticks arrive.
    pub(crate) const fn arms_on_redraw(&self) -> bool {
        !matches!(self.action, Action::Queue(Diagnostic::CreateSurface))
    }

    /// Returns whether the first run after the action shows the slow path:
    /// the step has one, and `kind` matches its first run but not the usual
    /// path's.
    pub(crate) fn takes_slow_path(&self, kind: RunKind) -> bool {
        self.slow_expect.is_some_and(|slow| {
            slow.first() == Some(&kind) && self.expect.first() != Some(&kind)
        })
    }

    /// Returns the runs to check against, for the path the step took.
    pub(crate) const fn expected(&self, slow: bool) -> &'static [RunKind] {
        match self.slow_expect {
            Some(slow_expect) if slow => slow_expect,
            _ => self.expect,
        }
    }
}

/// What a step does when it starts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Action {
    /// Nothing: the step watches GEEB's normal behaviour.
    None,

    /// Queue a diagnostic.
    Queue(Diagnostic),

    /// Busy-wait for this long before returning to GEEB.
    Stall(Duration),
}

/// Where the current step is.
#[derive(Clone, Copy)]
pub(crate) enum Phase {
    /// Waiting for a run the action can start on.
    Arm,

    /// The action has run. `seen` counts the runs checked since then, `ok`
    /// is whether they all passed, and `slow` is whether the first run chose
    /// the step's slow path.
    Watch { seen: usize, ok: bool, slow: bool },

    /// The checks have run. Waiting out the rest of the step.
    Settle,
}

/// How long the `stall` step busy-waits. Long enough that the fallback tick
/// is due before the next redraw.
const STALL: Duration = MAX_DT.saturating_add(Duration::from_millis(20));

/// Busy-waits for `time`, to simulate a run that overruns `max_dt`.
///
/// It spins instead of sleeping, because the main thread can't sleep on the
/// web.
pub(crate) fn stall(time: Duration) {
    let start = Instant::now();
    while start.elapsed() < time {
        std::hint::spin_loop();
    }
}

// Dark colours for each step, so a change of step is easy to see.

const COLOR_GREY: wgpu::Color = wgpu::Color {
    r: 0.20,
    g: 0.20,
    b: 0.20,
    a: 1.00,
};

const COLOR_RED: wgpu::Color = wgpu::Color {
    r: 0.33,
    g: 0.00,
    b: 0.00,
    a: 1.00,
};

const COLOR_GREEN: wgpu::Color = wgpu::Color {
    r: 0.00,
    g: 0.20,
    b: 0.00,
    a: 1.00,
};

const COLOR_BLUE: wgpu::Color = wgpu::Color {
    r: 0.00,
    g: 0.00,
    b: 0.25,
    a: 1.00,
};

const COLOR_YELLOW: wgpu::Color = wgpu::Color {
    r: 0.25,
    g: 0.25,
    b: 0.00,
    a: 1.00,
};

const COLOR_PURPLE: wgpu::Color = wgpu::Color {
    r: 0.20,
    g: 0.00,
    b: 0.25,
    a: 1.00,
};

const COLOR_CYAN: wgpu::Color = wgpu::Color {
    r: 0.00,
    g: 0.20,
    b: 0.20,
    a: 1.00,
};

const COLOR_ORANGE: wgpu::Color = wgpu::Color {
    r: 0.30,
    g: 0.12,
    b: 0.00,
    a: 1.00,
};

const COLOR_PINK: wgpu::Color = wgpu::Color {
    r: 0.30,
    g: 0.00,
    b: 0.15,
    a: 1.00,
};
