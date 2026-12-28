//! A diagnostic cart that drives GEEB's runtime through its surface failure
//! and recovery paths, and checks each one, with a test pattern for checking
//! the present's encoding by eye and in screenshots.
//!
//! > **AI disclosure:** most of this cart's code, and all of its
//! > documentation, was drafted by an AI assistant.
//!
//! # Running it
//!
//! It's a crate of its own, which turns on `geeb`'s `diagnostics` feature, so
//! no feature flags are needed.
//!
//! - Native: `cargo run -p diagnostics`
//! - Web: `scripts/web/serve.sh diagnostics`, then open <http://127.0.0.1:8000>. The
//!   output goes to the browser console; save it with "Save all messages to
//!   file" from the console's context menu.
//!
//! # What a run does
//!
//! The settings at the top of this file choose what each part does.
//!
//! 1. **Startup.** [`STARTUP`] sets what happens to the surface while the
//!    GPU request is pending. A startup gate holds the script back until the
//!    first run that draws, checks that the scenario behaved as expected, and
//!    recreates the surface itself after [`PendingSurface::Destroy`].
//! 2. **The script.** [`STEPS`] runs in order. Each step performs an action,
//!    checks the runs that follow it, and clears the framebuffer to its own
//!    colour so the running step is visible. The test pattern, uploaded once
//!    in init, is copied over the clear; it should survive every step.
//! 3. **The soak.** For [`SOAK`], by the wall clock, every run's `dt` is
//!    checked, and only notable runs are logged. Minimise the window or hide
//!    the tab during it.
//! 4. **The ending.** With [`ENDING`] set to [`Ending::None`], the cart exits.
//!    Otherwise it triggers a fatal error, and the report callback checks that
//!    the error was the expected one. It waits for the files exercise.
//!
//! The files exercise runs beside all of this from the first run: reads from
//! the cart's `data/` folder, and writes to `/save/` and NVRAM that the next
//! run checks. Set [`FILES_ONLY`] to run it alone and exit once it's done.
//!
//! Every step logs each run it watched, then a line starting with `PASS` or
//! `FAIL`. The script ends with a summary, which also counts `dt` misses in
//! the runs no step watches: the startup gate's runs, the run each step arms
//! on, and the runs while a step settles. Those runs only log a line when
//! they miss.
//!
//! Leave the window alone until the script is done. Resizing, minimising or
//! maximising it sends events that each request a redraw, so a step that
//! expects the fallback tick after a skipped frame sees a Redraw first and
//! fails. Those failures say nothing about GEEB. Resize during the soak
//! instead, which only checks `dt`.
//!
//! # Reading the code
//!
//! Start with the settings below, then the [`Cart`] impl: `tick` and `draw`
//! turn each pass of GEEB's loop into a [`Run`] and hand it to
//! [`DiagnosticCart::run`], which drives the startup gate, the script and the
//! soak. The helpers follow in the order they're called.
//!
//! - [`run`]: the kinds of run, and the `dt` and coalescing checks every run
//!   gets.
//! - [`script`]: the steps, their actions and what each one expects.
//! - [`soak`]: the soak after the script.
//! - [`pattern`]: the test pattern, and what each part should read.
//! - [`files`]: the files exercise, and what each check expects.

#![forbid(unsafe_code)]

mod files;
mod pattern;
mod run;
mod script;
mod soak;

use std::fmt::Display;

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, TimingSettings, WindowSettings},
    diagnostics::{Diagnostic, PendingSurface, SimulatedAcquire, StartupDiagnostics},
    geeb_main,
    time::{Duration, Instant},
    wgpu,
};

use files::FilesExercise;
use pattern::Pattern;
use run::{Run, RunKind, millis};
use script::{Action, Phase, STEPS, stall};
use soak::SoakState;

// Settings for a run. Change these between runs.

/// The shortest interval between ticks, and the smallest `dt`. A redraw that
/// starts sooner after the last tick only draws. The checks compare against
/// it.
const MIN_DT: Duration = Duration::from_millis(1);

/// The largest `dt`, and the fallback tick's interval. The checks compare
/// `dt` against it.
const MAX_DT: Duration = Duration::from_millis(50);

/// What to do while the GPU request is pending.
///
/// Set `gpu_request_delay` to something like
/// `Some(Duration::from_secs(2))` when testing a [`PendingSurface`] scenario,
/// so the request stays pending long enough for it to matter.
const STARTUP: StartupDiagnostics =
    StartupDiagnostics { gpu_request_delay: None, pending_surface: PendingSurface::Keep };

/// How long the soak lasts, by the wall clock. Zero skips it.
///
/// It needs to be long enough to minimise and restore the window, or hide
/// and show the tab, while it runs.
const SOAK: Duration = Duration::from_secs(15);

/// Whether the soak logs every run, rather than only the notable ones.
const SOAK_LOG_ALL: bool = false;

/// The fatal scenario to finish with, after the script and the soak.
const ENDING: Ending = Ending::None;

/// Whether to run only the files exercise, skipping the script, the soak and
/// the ending, and exit once it's done.
const FILES_ONLY: bool = false;

// Tolerances for the checks. These rarely need changing.

/// How far `dt` may differ from the cart's own measurement.
///
/// GEEB and the cart read the clock at slightly different points in a run,
/// and Firefox quantises the clock to 1 ms, so each of the two readings can be
/// up to 1 ms off.
const DT_TOLERANCE: Duration = Duration::from_micros(2500);

/// How many times longer than the typical redraw interval a Redraw has to
/// take to count as a hitch in the soak.
const HITCH_FACTOR: u32 = 2;

/// The fatal scenario that ends the run.
#[expect(dead_code, reason = "only the variant chosen in `ENDING` is constructed")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Exit normally once the script is done.
    None,

    /// Lose the device. The report should receive the simulated loss message.
    LoseDevice,

    /// Lose the surface on two acquires in a row. The report should receive
    /// `SurfaceLostRepeatedly`.
    LostTwice,
}

/// The diagnostic cart's state.
struct DiagnosticCart {
    /// Where the cart is in its startup.
    startup: Startup,

    /// The index of the current step in [`STEPS`]. Equal to its length once
    /// the script is done.
    step: usize,

    /// Where the current step is.
    phase: Phase,

    /// Game time since the current step started.
    elapsed: Duration,

    /// The number of steps that passed.
    passed: u32,

    /// The number of steps that failed.
    failed: u32,

    /// The number of ticks no step or soak watched whose `dt` missed time
    /// since the previous tick.
    unwatched_misses: u32,

    /// Where the soak is.
    soak: SoakState,

    /// Whether the ending's action has been taken.
    ending_queued: bool,

    /// The current run, from a `tick` with `drawn_tick` set until the
    /// `draw` that follows it.
    pending: Option<Run>,

    /// When the last tick started.
    last_tick: Instant,

    /// When the last run started.
    last_run: Instant,

    /// The kind of the last run, or `None` before the first.
    last_kind: Option<RunKind>,

    /// The test pattern, copied into the framebuffer after each clear.
    pattern: Pattern,

    /// The files exercise, polled on every run.
    files: FilesExercise,
}

/// Where the cart is in its startup, before the script runs.
enum Startup {
    /// Counting runs before the first one that draws.
    Waiting {
        /// The runs so far that didn't draw.
        runs: u32,

        /// Whether the cart has queued `CreateSurface` to end a
        /// [`PendingSurface::Destroy`] startup.
        created: bool,
    },

    /// The script is running.
    Started,
}

impl Cart for DiagnosticCart {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|init| {
                Self::log_settings(init);
                Ok(Self::new(init))
            }),
            config: CartConfig {
                timing: TimingSettings { min_dt: MIN_DT, max_dt: MAX_DT, ..TimingSettings::default() },
                diagnostics: STARTUP,
                window: WindowSettings { fullscreen: false, ..Default::default() },
                ..CartConfig::default()
            },
            report: Some(Box::new(Self::check_ending)),
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) {
        let now = Instant::now();
        let run = Run {
            kind: if ctx.drawn_tick() { RunKind::Redraw } else { RunKind::Tick },
            previous: self.last_kind,
            dt: Some(dt),
            since_tick: now.duration_since(self.last_tick),
            since_previous: now.duration_since(self.last_run),
            started: now,
        };
        self.last_tick = now;
        self.last_run = now;
        self.last_kind = Some(run.kind);
        self.elapsed += dt;

        // With `drawn_tick` set, `draw` follows in the same run, and the run
        // is handled there.
        if run.kind == RunKind::Redraw {
            self.pending = Some(run);
        } else {
            self.run(ctx, &run);
        }
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        // No pending run means this run didn't tick.
        let run = self.pending.take().unwrap_or_else(|| {
            let now = Instant::now();
            let run = Run {
                kind: RunKind::Draw,
                previous: self.last_kind,
                dt: None,
                since_tick: now.duration_since(self.last_tick),
                since_previous: now.duration_since(self.last_run),
                started: now,
            };
            self.last_run = now;
            self.last_kind = Some(RunKind::Draw);
            run
        });
        self.run(ctx, &run);

        // Clears to the current step's colour, then copies the pattern over
        // it. Once the script is done, the framebuffer keeps the last step's
        // colour and the pattern.
        if self.step < STEPS.len() {
            let view = ctx.framebuffer();
            drop(ctx.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(STEPS[self.step].colour),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            self.pattern.copy_to(ctx);
        }
    }
}

impl DiagnosticCart {
    /// Creates the cart, waiting at the startup gate, and uploads the test
    /// pattern.
    fn new(ctx: &CartCtx<'_>) -> Self {
        // GEEB resets its timer once init returns, so the cart's clock starts
        // after the pattern is built. Otherwise the first `since_tick`
        // includes the build, which `dt` never sees.
        let pattern = Pattern::new(ctx);
        let now = Instant::now();
        Self {
            startup: Startup::Waiting { runs: 0, created: false },
            step: 0,
            phase: Phase::Arm,
            elapsed: Duration::default(),
            passed: 0,
            failed: 0,
            unwatched_misses: 0,
            soak: SoakState::NotStarted,
            ending_queued: false,
            pending: None,
            last_tick: now,
            last_run: now,
            last_kind: None,
            pattern,
            files: FilesExercise::new(),
        }
    }

    /// Logs the settings this run uses, and the adapter, its features and
    /// the device's limits, so each log records what it ran with and runs
    /// can be compared across machines and browsers.
    fn log_settings(ctx: &CartCtx<'_>) {
        log::info!(
            "settings: min_dt {MIN_DT:?}, max_dt {MAX_DT:?}, startup {STARTUP:?}, soak {SOAK:?}, ending {ENDING:?}, files only {FILES_ONLY}"
        );
        log::info!(
            "leave the window alone until \"script done\": resizing, minimising or maximising it makes steps that expect a Tick fail"
        );

        let info = ctx.adapter().get_info();
        log::info!(
            "adapter: {} ({:?}, {:?}), driver: {} {}",
            info.name,
            info.device_type,
            info.backend,
            info.driver,
            info.driver_info,
        );

        // A software adapter renders correctly, just slowly, so a run on one
        // looks fine on screen. Its timing says nothing about the GPU, so the
        // warning goes at the top of the log, where it can't be missed.
        if info.device_type == wgpu::DeviceType::Cpu {
            log::warn!(
                "software adapter: frame timing reflects the CPU, not the GPU. \
                 On the web this is the browser's fallback adapter; on Chrome \
                 for Linux, check the flags in docs/notes/web.md"
            );
        }

        log::info!("adapter info: {info:#?}");
        log::info!("adapter features: {:?}", ctx.adapter().features());
        log::info!("adapter limits: {:#?}", ctx.adapter().limits());
        log::info!("device features: {:?}", ctx.device().features());
        log::info!("device limits: {:#?}", ctx.device().limits());
    }

    /// The report callback: checks that a fatal error is the one [`ENDING`]
    /// asked for. Any other fatal error is a failure.
    fn check_ending(message: &(dyn Display + 'static)) {
        let message = message.to_string();
        let expected = match ENDING {
            Ending::None => None,
            Ending::LoseDevice => Some("cart requested device loss"),
            Ending::LostTwice => Some("lost consecutively"),
        };
        match expected {
            Some(text) if message.contains(text) => log::info!("PASS ending: {message}"),
            _ => log::error!("FAIL ending: unexpected fatal error: {message}"),
        }
    }

    /// Handles one complete run: the files exercise, then the startup gate,
    /// then the script, unless [`FILES_ONLY`] is set.
    ///
    /// A run that neither a step nor the soak checks has its `dt` checked
    /// here instead.
    fn run(&mut self, ctx: &mut CartCtx<'_>, run: &Run) {
        self.files.poll(ctx);
        if FILES_ONLY {
            if self.files.is_done() && !self.ending_queued {
                self.ending_queued = true;
                ctx.exit();
            }
            return;
        }

        if !self.is_watched() {
            self.check_unwatched(run);
        }
        if self.startup(ctx, run) {
            self.advance(ctx, run);
        }
    }

    /// Returns whether the next run is checked by a step or by the soak.
    ///
    /// A step checks the runs in its `Watch` phase, and the soak checks
    /// every run while it lasts. Startup runs, arming runs, settling runs
    /// and the ending's runs aren't checked by either.
    const fn is_watched(&self) -> bool {
        if matches!(self.startup, Startup::Waiting { .. }) {
            return false;
        }
        if self.step < STEPS.len() {
            return matches!(self.phase, Phase::Watch { .. });
        }
        self.soak.is_watching()
    }

    /// Checks the `dt` of a run no step or soak watches, and logs and counts
    /// it only if it misses.
    fn check_unwatched(&mut self, run: &Run) {
        if run.dt_covers_since_tick() {
            return;
        }
        self.unwatched_misses += 1;
        log::info!("  FAIL unwatched run: {}, dt misses time since the last tick", run.describe());
    }

    /// Runs the startup gate, and returns whether the script can run.
    ///
    /// The gate opens on the first run that draws, and checks how many runs
    /// came before it. With [`PendingSurface::Keep`] or
    /// [`PendingSurface::Cycle`], the first run should draw. With
    /// [`PendingSurface::Destroy`], there's no surface, so only fallback
    /// ticks run until the cart queues `CreateSurface` on the fourth run. If
    /// drawing hasn't started after 20 runs, the cart reports a failure and
    /// exits.
    fn startup(&mut self, ctx: &mut CartCtx<'_>, run: &Run) -> bool {
        let Startup::Waiting { runs, created } = &mut self.startup else { return true };

        if run.kind != RunKind::Tick {
            let expected = matches!(STARTUP.pending_surface, PendingSurface::Destroy);
            let ok = expected == (*runs > 0);
            log::info!(
                "{} startup: {runs} runs before the first draw, which was a {:?} run",
                if ok { "PASS" } else { "FAIL" },
                run.kind,
            );
            self.startup = Startup::Started;
            // The first step's time starts now, not at init.
            self.elapsed = Duration::default();
            return true;
        }

        *runs += 1;
        if *runs == 4 && !*created {
            ctx.queue_diagnostic(Diagnostic::CreateSurface);
            *created = true;
        }
        if *runs > 20 {
            log::error!("FAIL startup: still no surface after {runs} runs");
            ctx.exit();
        }
        false
    }

    /// Moves the script on by one run.
    ///
    /// A step arms by performing its action, checks each run it expects, and
    /// then settles until its time is up. Once every step is done, this runs
    /// the soak, then the ending.
    fn advance(&mut self, ctx: &mut CartCtx<'_>, run: &Run) {
        let Some(step) = STEPS.get(self.step) else {
            if self.soak.observe(run) {
                self.finish(ctx, run);
            }
            return;
        };

        self.phase = match self.phase {
            Phase::Arm if step.arms_on_redraw() && run.kind != RunKind::Redraw => Phase::Arm,
            Phase::Arm => {
                log::info!("step {}: {}", self.step, step.name);
                match step.action {
                    Action::None => {}
                    Action::Queue(diagnostic) => ctx.queue_diagnostic(diagnostic),
                    Action::Stall(time) => stall(time),
                }
                Phase::Watch { seen: 0, ok: true, slow: false }
            }
            Phase::Watch { seen, ok, slow } => {
                // The first run decides which path the step took.
                let slow = slow || (seen == 0 && step.takes_slow_path(run.kind));
                if slow && seen == 0 {
                    log::info!(
                        "  slow path: the recovery outlasted max_dt, so the fallback tick ran first ({} after the last run)",
                        millis(run.since_previous),
                    );
                }
                let expect = step.expected(slow);
                let ok = Self::check(seen + 1, expect[seen], run) && ok;
                if seen + 1 < expect.len() {
                    Phase::Watch { seen: seen + 1, ok, slow }
                } else {
                    if ok {
                        self.passed += 1;
                    } else {
                        self.failed += 1;
                    }
                    log::info!("{} {}", if ok { "PASS" } else { "FAIL" }, step.name);
                    Phase::Settle
                }
            }
            Phase::Settle if self.elapsed >= step.duration => {
                self.step += 1;
                self.elapsed = Duration::default();
                if self.step == STEPS.len() {
                    log::info!(
                        "script done: {} passed, {} failed, {} dt misses in unwatched runs",
                        self.passed,
                        self.failed,
                        self.unwatched_misses,
                    );
                    if self.failed > 0 {
                        log::info!(
                            "if the window was resized, minimised or maximised during the script, \
                             ignore failures where a Redraw came instead of an expected Tick, and rerun without touching it",
                        );
                    }
                }
                Phase::Arm
            }
            Phase::Settle => Phase::Settle,
        };
    }

    /// Checks the `index`th run after an action against what was expected,
    /// logs it, and returns whether it passed.
    ///
    /// An expected Redraw also accepts a coalesced Draw.
    fn check(index: usize, want: RunKind, run: &Run) -> bool {
        let kind_ok = run.kind == want || (want == RunKind::Redraw && run.is_coalesced());
        let time_ok = run.dt_covers_since_tick();
        log::info!(
            "  {} run {index}: {} (expected {want:?}){}",
            if kind_ok && time_ok { "ok  " } else { "FAIL" },
            run.describe(),
            if time_ok { "" } else { ", dt misses time since the last tick" },
        );
        kind_ok && time_ok
    }

    /// Runs the ending, on the first run that draws once the script is done
    /// and the files exercise has finished.
    ///
    /// Starting on a run that draws means a redraw is already requested, so
    /// the queued results reach an acquire straight away.
    fn finish(&mut self, ctx: &mut CartCtx<'_>, run: &Run) {
        if self.ending_queued || run.kind == RunKind::Tick || !self.files.is_done() {
            return;
        }
        self.ending_queued = true;
        match ENDING {
            Ending::None => ctx.exit(),
            Ending::LoseDevice => ctx.queue_diagnostic(Diagnostic::LoseDevice),
            // A lost acquire runs nothing, so the cart can't queue the second
            // loss in time. Both are queued at once, and the acquires on the
            // lost surface and on its replacement each take one.
            Ending::LostTwice => {
                ctx.queue_diagnostic(Diagnostic::SurfaceResult(SimulatedAcquire::Lost));
                ctx.queue_diagnostic(Diagnostic::SurfaceResult(SimulatedAcquire::Lost));
            }
        }
    }
}

geeb_main!(DiagnosticCart, "moe", "notvery", "geeb-diagnostics");
