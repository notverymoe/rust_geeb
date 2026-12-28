//! A timing cart: runs GEEB's loop freely for a set time, slows frames on
//! purpose, records the timing of every run, and saves the samples for
//! later replay (`docs/notes/hitch-compensation.md`).
//!
//! > **AI disclosure:** this cart's code and documentation were drafted by an
//! > AI assistant.
//!
//! # Running it
//!
//! It's a crate of its own, which turns on `geeb`'s `diagnostics` feature.
//! Build it with optimisations, so the cart's and GEEB's own overhead stays
//! small next to the intervals it measures:
//!
//! - Native: `cargo run -p timing --release`, from the repository root. The
//!   samples are written to `target/timing/`.
//! - Web: `scripts/web/serve.sh timing release`, then open
//!   <http://127.0.0.1:8000>. The samples are downloaded as a file when the
//!   run ends. If the download fails, they're logged to the console instead.
//!
//! Change the settings below between runs, and set [`LABEL`] to say what each
//! run was (`"latency1"`, `"vrr-cpu"`), so the file names tell runs apart.
//!
//! # What a run does
//!
//! 1. **Warm-up.** For [`WARMUP`], the cart only records, so the typical
//!    interval settles before anything is disturbed.
//! 2. **The run.** Until [`RUN_TIME`], by the wall clock, every run is
//!    recorded. Every [`DISRUPT_EVERY`], the next disruption in [`PATTERN`]
//!    slows one or more frames by busy-waiting, and the square turns orange
//!    for a moment, so what follows can be matched by eye. With [`CPU_WORK`]
//!    set, every frame also busy-waits, so the loop runs below the refresh
//!    rate.
//! 3. **The ending.** The cart flags slow intervals, catch-up bursts and long
//!    blocks, logs a summary, saves the samples, and exits.
//!
//! The white square moves [`SPEED`] framebuffer pixels per second of game
//! time, back and forth, in whole pixels. At a steady rate it moves in even
//! steps. Uneven `dt` shows up as uneven steps, and a catch-up burst as a
//! crawl and then a jump.
//!
//! Hide, minimise or cover the window during a run to record what arrives
//! while nothing is visible: fallback ticks show up as `Tick` rows.
//!
//! # The samples file
//!
//! A CSV file: `#` lines with the run's settings and adapter, then a header
//! row, then one row per run. Times are whole microseconds since the cart's
//! init, apart from the two web columns, which are milliseconds as the
//! browser reports them. An empty cell means the value doesn't apply to that
//! run.
//!
//! | Column | Meaning |
//! |---|---|
//! | `run` | The run's index, from 0. |
//! | `kind` | `Redraw` (`tick`, then `draw`), `Tick` (the fallback tick) or `Draw` (`draw` alone). |
//! | `entry_us` | When the run's first callback started, by the cart's clock. |
//! | `dt_us` | The `dt` GEEB passed to `tick`. |
//! | `redraw_requested_us` | When GEEB received `RedrawRequested`. |
//! | `acquired_us` | When the acquire returned. On native it's also GEEB's tick time; on web `dt` comes from the document timeline. |
//! | `present_called_us` | When the previous frame's present was called. |
//! | `present_took_us` | How long the previous frame's present took. |
//! | `interval_us` | `acquired_us` minus the previous drawing run's. |
//! | `wait_us` | `acquired_us` minus `present_called_us`: how long the loop waited on the display or the GPU (hitch compensation's wait). |
//! | `cart_us` | How long the cart's own callbacks took, busy-waits included. |
//! | `event` | The disruption this run carried, if any: `slow:1.60` (one frame of 1.6 typical intervals), `spread:1.25x3:2/3` (the second of three frames of 1.25), `block:73ms`. |
//! | `timeline_ms` | Web only: `document.timeline.currentTime` during the run. |
//! | `raf_ms` | Web only: the timestamp the cart's own `requestAnimationFrame` callback received for this frame. |
//! | `typical_us` | The typical interval before this run. |
//! | `late_us` | Hitch compensation's lateness after this run: how far the loop had fallen behind the display, less its drain, and reset by a run that waited (see [`analysis`]). |
//! | `flags` | Any of `warmup`, `after_tick`, `slow`, `burst` and `stall`, as [`analysis`] defines them. |
//! | `average_us` | GEEB's average frame time during the run, from `PerfMon`, empty while it has none. |
//!
//! A disruption's own run carries the `event`, but the slow interval it
//! causes shows on the run after it, because an interval ends at an acquire.
//!
//! # Reading the summary
//!
//! The summary goes to the log before the samples are saved. It gives the
//! spread of steady intervals, acquire and present times and waits; the
//! slow intervals, bursts and long blocks, split into those that followed a
//! disruption and those that didn't; one line per disruption with the
//! intervals that followed it, each marked `S` (slow), `B` (burst), `X`
//! (stall), `T` (after a fallback tick) or `W` (warm-up); and game time over
//! wall time. On web it also compares the intervals measured from the
//! document timeline and from `performance.now()`, and checks that the
//! timeline reads the same time `requestAnimationFrame` passes its callbacks.
//!
//! Last, it checks GEEB's average frame time against a replay of the logged
//! frames (see [`average`]): how many runs agree, and what each fallback tick
//! did to the average. The `block` disruption runs past `max_dt`, so its
//! fallback tick should keep the average; minimise the window during a run
//! to see an idle one empty it.
//!
//! # Reading the code
//!
//! Start with the settings below, then the [`Cart`] impl: `tick` and `draw`
//! turn each run into a [`Sample`], applying any disruption in `draw`.
//!
//! - [`sample`]: one recorded run, and the samples file.
//! - [`disrupt`]: the disruptions and their schedule.
//! - [`analysis`]: the flags and the summary.
//! - [`average`]: the check of GEEB's average frame time.
//! - [`square`]: the moving square.
//! - [`platform`]: the browser's frame times, and saving the samples.

#![forbid(unsafe_code)]

mod analysis;
mod average;
mod disrupt;
mod platform;
mod sample;
mod square;

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, GraphicsSettings, PresentSettings, TimingSettings, WindowSettings},
    diagnostics::{FrameCheckpoints, FrameTiming},
    geeb_main,
    time::{Duration, Instant},
    wgpu,
};

use analysis::Typical;
use disrupt::{Disruption, Schedule, spin_until};
use platform::FrameClock;
use sample::{Present, RunKind, Sample, Timing};
use square::Square;

// Settings for a run. Change these between runs.

/// A word or two saying what this run is, added to the samples file's name.
const LABEL: &str = "run";

/// How long the run lasts, by the wall clock, warm-up included.
const RUN_TIME: Duration = Duration::from_secs(30);

/// The shortest interval between ticks. A redraw that starts sooner after
/// the last tick only draws.
const MIN_DT: Duration = Duration::from_millis(1);

/// The largest `dt`, and the fallback tick's interval, matching GEEB's
/// default. An interval, acquire or present longer than this is
/// flagged as a stall.
const MAX_DT: Duration = Duration::from_millis(53);

/// How far back GEEB's average frame time looks, matching GEEB's default.
/// The summary replays the average over the same window.
const AVERAGE_PERIOD: Duration = Duration::from_secs(1);

/// The swapchain's maximum frame latency, 1 or 2: GEEB's
/// `PresentSettings::maximum_frame_latency`, matching GEEB's default. Set it
/// to 1 to compare: on Wayland it measured no difference, and frames
/// queue past it on XWayland. It has no effect on web.
const FRAME_LATENCY: u32 = 2;

/// Whether the window starts borderless fullscreen. Adaptive sync usually
/// only applies to fullscreen windows. Ignored on web.
const FULLSCREEN: bool = false;

/// How long every frame's work takes, from the acquire to the end of `draw`,
/// by busy-waiting, or `None` to run freely.
///
/// Longer than the refresh interval, it makes the loop CPU-bound, for checking
/// hitch compensation's pacing gate: on a VRR display, pick a value inside
/// its range (10 ms on a 240 Hz display), and at a fixed 60 Hz, 20 ms.
const CPU_WORK: Option<Duration> = None;

/// How long the cart records before the first disruption.
const WARMUP: Duration = Duration::from_secs(2);

/// The time between the starts of two disruptions, by the wall clock: long
/// enough for any burst to finish and the typical interval to settle.
const DISRUPT_EVERY: Duration = Duration::from_millis(1500);

/// The disruptions, used in turn. Leave it empty to run undisturbed.
///
/// What a disruption costs depends on how the platform paces frames. At a
/// fixed refresh rate, a frame's interval rounds up to whole refreshes, so
/// any frame over one refresh misses it, unless the swapchain has a frame
/// queued to cover it. With adaptive sync, the display waits for the frame,
/// so the interval is about the frame's work plus a fixed turnaround (about
/// 0.6 ms on KWin, most of it the compositor's).
///
/// - 1.6 and 2.5 typical intervals: a classic slow frame, which drains the
///   swapchain where one is queued, and should be followed by a catch-up
///   burst. They're kept off whole numbers, which land on a refresh and
///   cost one more than they should when the present just misses it, and
///   2.5 stays under `max_dt` at 60 Hz, so it doesn't become a fallback
///   tick.
/// - Three and two frames of 1.25: a slowdown spread over several frames.
///   With adaptive sync, or a queued frame to absorb them, none is slow on
///   its own, and hitch compensation's lateness should catch three, but not
///   two, with its drain. At a fixed rate with nothing queued, each is a
///   missed refresh instead.
/// - One frame of 1.3: just under the slow test with adaptive sync, or where
///   the swapchain absorbs it.
/// - 20 ms past `max_dt`: a long block, which the `max_dt` clamp cuts short.
const PATTERN: &[Disruption] = &[
    Disruption::Slow(1.6),
    Disruption::Spread { frames: 3, periods: 1.25 },
    Disruption::Slow(2.5),
    Disruption::Spread { frames: 2, periods: 1.25 },
    Disruption::Slow(1.3),
    Disruption::Block(MAX_DT.saturating_add(Duration::from_millis(20))),
];

/// How fast the square moves, in framebuffer pixels per second of game time.
///
/// 720 is a whole number of pixels per frame at 60, 120, 144 and 240 Hz (12,
/// 6, 5 and 3), so at those rates a steady `dt` moves it in even steps.
const SPEED: f64 = 720.0;

/// How long the square stays orange after a disruption starts, in game time.
const MARK_TIME: Duration = Duration::from_millis(250);

/// The timing cart's state.
struct TimingCart {
    /// When init finished. Every recorded time is measured from here.
    origin: Instant,

    /// The settings and adapter, written as `#` lines at the top of the
    /// samples file.
    header: Vec<(&'static str, String)>,

    /// Every finished run, in order.
    samples: Vec<Sample>,

    /// The current run, from a `tick` with `drawn_tick` set until the `draw`
    /// that follows it.
    pending: Option<Pending>,

    /// The sum of every `dt`.
    game_time: Duration,

    /// The typical interval between drawing runs, kept live for sizing the
    /// disruptions.
    typical: Typical,

    /// When the last drawing run's acquire returned. `None` before the first,
    /// and after a fallback tick, so the interval across a tick isn't
    /// averaged.
    last_acquired: Option<Instant>,

    /// When the next disruption starts, and the one in progress.
    schedule: Schedule,

    /// The moving square.
    square: Square,

    /// The square is orange until game time reaches this.
    marked_until: Duration,

    /// Reads the browser's frame times. Does nothing on native.
    frame_clock: FrameClock,

    /// Whether the run has ended and the samples have been saved.
    done: bool,
}

/// A run in progress.
struct Pending {
    /// The run, filled in as it goes.
    sample: Sample,

    /// When the run's first callback started.
    entered: Instant,

    /// When the run's acquire returned, for timing the busy-waits. `None` on
    /// the fallback tick.
    acquired: Option<Instant>,
}

impl Cart for TimingCart {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|init| Ok(Self::new(init))),
            config: CartConfig {
                timing: TimingSettings { min_dt: MIN_DT, max_dt: MAX_DT, period_frame_time_avg: AVERAGE_PERIOD },
                graphics: GraphicsSettings {
                    presentation: PresentSettings { maximum_frame_latency: FRAME_LATENCY },
                    ..GraphicsSettings::default()
                },
                window: WindowSettings {
                    title: "GEEB timing".to_owned(),
                    fullscreen: FULLSCREEN,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) {
        self.game_time += dt;
        let kind = if ctx.drawn_tick() { RunKind::Redraw } else { RunKind::Tick };
        let pending = self.begin(ctx, kind, Some(dt));

        // With `drawn_tick` set, `draw` follows in the same run, and the run
        // is finished there.
        if kind == RunKind::Redraw {
            self.pending = Some(pending);
        } else {
            self.finish_run(ctx, pending);
        }
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        // No pending run means this run didn't tick.
        let mut pending = self.pending.take().unwrap_or_else(|| self.begin(ctx, RunKind::Draw, None));

        // Disruptions are sized in typical intervals, so they wait until
        // there is one. Only drawing runs carry them, so their work can be
        // measured from the acquire.
        let event = if self.typical.get().is_some() { self.schedule.next(pending.sample.entry) } else { None };
        if let Some(event) = event {
            if event.frame == 0 {
                self.marked_until = self.game_time + MARK_TIME;
            }
            pending.sample.event = Some(event);
        }

        self.square.draw(ctx, self.game_time, self.game_time < self.marked_until);

        // The run's work lasts as long as the longer of the disruption's and
        // `CPU_WORK`, counted from the acquire.
        let work = event.and_then(|event| event.disruption.work(self.typical.get())).max(CPU_WORK);
        if let (Some(acquired), Some(work)) = (pending.acquired, work) {
            spin_until(acquired + work);
        }

        self.finish_run(ctx, pending);
    }
}

impl TimingCart {
    /// Creates the cart, logs the settings and the adapter, and uploads the
    /// square.
    fn new(ctx: &CartCtx<'_>) -> Self {
        let header = Self::header(ctx);
        for (key, value) in &header {
            log::info!("{key}: {value}");
        }
        Self::warn_about_setup(ctx);

        let square = Square::new(ctx);

        // About 500 runs a second covers a 480 Hz display without growing.
        let capacity = (RUN_TIME.as_secs() as usize + 1) * 500;

        // GEEB resets its timer once init returns, so the cart's clock starts
        // after the square is uploaded, as GEEB's does.
        Self {
            origin: Instant::now(),
            header,
            samples: Vec::with_capacity(capacity),
            pending: None,
            game_time: Duration::ZERO,
            typical: Typical::default(),
            last_acquired: None,
            schedule: Schedule::new(PATTERN, WARMUP, DISRUPT_EVERY),
            square,
            marked_until: Duration::ZERO,
            frame_clock: FrameClock::new(),
            done: false,
        }
    }

    /// Returns the settings and the adapter, as key and value pairs for the
    /// log and the samples file.
    fn header(ctx: &CartCtx<'_>) -> Vec<(&'static str, String)> {
        let info = ctx.adapter().get_info();
        let framebuffer = ctx.framebuffer().texture();
        let pattern: Vec<String> = PATTERN.iter().copied().map(Disruption::name).collect();
        vec![
            ("format", "geeb timing samples 2".to_owned()),
            ("platform", platform::NAME.to_owned()),
            ("label", LABEL.to_owned()),
            ("run_time", format!("{RUN_TIME:?}")),
            ("min_dt", format!("{MIN_DT:?}")),
            ("max_dt", format!("{MAX_DT:?}")),
            ("average_period", format!("{AVERAGE_PERIOD:?}")),
            ("frame_latency", FRAME_LATENCY.to_string()),
            ("fullscreen", FULLSCREEN.to_string()),
            ("cpu_work", format!("{CPU_WORK:?}")),
            ("warmup", format!("{WARMUP:?}")),
            ("disrupt_every", format!("{DISRUPT_EVERY:?}")),
            ("pattern", pattern.join(" ")),
            ("speed", format!("{SPEED} px/s")),
            ("framebuffer", format!("{}x{}", framebuffer.width(), framebuffer.height())),
            ("adapter", format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend)),
            ("driver", format!("{} {}", info.driver, info.driver_info)),
        ]
    }

    /// Warns about setups whose timing says little: a software adapter, and
    /// an unoptimised build.
    fn warn_about_setup(ctx: &CartCtx<'_>) {
        if ctx.adapter().get_info().device_type == wgpu::DeviceType::Cpu {
            log::warn!(
                "software adapter: frame timing reflects the CPU, not the GPU. \
                 On the web this is the browser's fallback adapter; on Chrome \
                 for Linux, check the flags in docs/notes/web.md"
            );
        }
        if cfg!(debug_assertions) {
            log::warn!(
                "debug build: GEEB's own work is slower than in a release build, so build with --release (or the release profile on web)"
            );
        }
    }

    /// Starts recording a run, on its first callback.
    fn begin(&self, ctx: &CartCtx<'_>, kind: RunKind, dt: Option<Duration>) -> Pending {
        let entered = Instant::now();
        let timing = ctx.frame_timing();
        let frame = self.frame_clock.read();
        Pending {
            sample: Sample {
                kind,
                entry: self.since(entered),
                dt,
                timing: self.timing(timing),
                cart: Duration::ZERO,
                event: None,
                timeline: frame.timeline,
                raf: frame.raf,
                average: ctx.perf_mon().average_frame_time(),
            },
            entered,
            acquired: timing.current().map(FrameCheckpoints::acquired),
        }
    }

    /// Finishes recording a run, on its last callback, and ends the whole run
    /// once [`RUN_TIME`] is up.
    fn finish_run(&mut self, ctx: &mut CartCtx<'_>, mut pending: Pending) {
        pending.sample.cart = pending.entered.elapsed();

        match pending.acquired {
            Some(acquired) => {
                if let Some(last) = self.last_acquired {
                    self.typical.observe(acquired.saturating_duration_since(last));
                }
                self.last_acquired = Some(acquired);
            }
            None => self.last_acquired = None,
        }
        self.samples.push(pending.sample);

        if !self.done && self.origin.elapsed() >= RUN_TIME {
            self.done = true;
            self.end(ctx);
        }
    }

    /// Flags the samples, logs the summary, saves the samples and exits.
    ///
    /// If the samples can't be saved, they're logged as one message instead,
    /// so the run isn't lost.
    fn end(&self, ctx: &mut CartCtx<'_>) {
        let derived = analysis::analyse(&self.samples);
        for line in analysis::summarise(&self.samples, &derived).into_iter().chain(average::summarise(&self.samples)) {
            log::info!("{line}");
        }

        let csv = sample::to_csv(&self.header, &self.samples, &derived);
        let name = format!("timing-{}-{LABEL}-{}.csv", platform::NAME, platform::stamp());
        match platform::save(&name, &csv) {
            Ok(place) => log::info!("samples: {} runs, {place}", self.samples.len()),
            Err(err) => {
                log::error!("couldn't save the samples ({err}), so here they are:");
                log::info!("{csv}");
            }
        }
        ctx.exit();
    }

    /// Returns the time from init to `at`.
    fn since(&self, at: Instant) -> Duration {
        at.saturating_duration_since(self.origin)
    }

    /// Converts GEEB's readings for a redraw into times since init.
    fn timing(&self, timing: &FrameTiming) -> Option<Timing> {
        let current = timing.current()?;
        Some(Timing {
            redraw_requested: self.since(current.redraw_requested()),
            acquired: self.since(current.acquired()),
            present: timing
                .previous()
                .map(|prev| Present { called: self.since(prev.present_called()), took: prev.present_took() }),
        })
    }
}

geeb_main!(TimingCart, "moe", "notvery", "geeb-timing");
