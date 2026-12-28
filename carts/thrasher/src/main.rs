//! The load thrasher: a run of job stages that try to break GEEB's jobs,
//! while it watches the time between ticks, errors and cancellation.
//!
//! Each stage spawns its jobs, polls their handles once a tick, and logs a
//! pass or a failure with how many ticks and how long it took, and the
//! longest gap between ticks while it ran: on web, that's how much its jobs
//! held up the frame. The screen is grey while the run goes, then green if
//! every stage passed, or red. Natively it exits at the end; on web it stays,
//! so a hidden tab's run can be read afterwards.
//!
//! The stages cover many reads at once, one path read at once, missing files
//! and invalid paths, loads dropped mid-way, a chain of awaits in one job,
//! loaders reading the files a manifest names through their job's context,
//! loads that yield between steps (long enough to hide the tab during), one
//! long step that never yields, and jobs beside a GPU that fills the frame. Built with the `busy-loop` feature, it
//! ends by busy-looping on a job it just spawned, which hangs, with a warning
//! in debug builds.

#![forbid(unsafe_code)]

mod gpu;
mod stages;

use std::sync::Arc;

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, WindowSettings},
    geeb_main,
    time::{Duration, Instant},
    wgpu,
};

use gpu::GpuLoad;
use stages::{Kind, LiveJobs, Stage};

/// The screen while the run goes.
const RUNNING: wgpu::Color = wgpu::Color { r: 0.1, g: 0.1, b: 0.12, a: 1.0 };

/// The screen once every stage has passed.
const PASSED: wgpu::Color = wgpu::Color { r: 0.05, g: 0.35, b: 0.1, a: 1.0 };

/// The screen once any stage has failed.
const FAILED: wgpu::Color = wgpu::Color { r: 0.45, g: 0.05, b: 0.05, a: 1.0 };

/// How long cancelled jobs may take to go before the stage fails.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// The cart: the stage being run, and what the run has found.
struct Thrasher {
    /// The index of the next stage to start.
    next: usize,

    /// The stage being run, if any.
    stage: Option<Stage>,

    /// What keeps the GPU busy, in the stage that needs it.
    gpu: GpuLoad,

    /// How many jobs that count themselves are still live.
    live: Arc<LiveJobs>,

    /// When the last tick started.
    last_tick_at: Option<Instant>,

    /// How many stages failed.
    failures: usize,

    /// Whether every stage has run.
    done: bool,
}

impl Thrasher {
    fn new(ctx: &CartCtx<'_>) -> Self {
        log::info!("thrasher: starting the run");
        Self {
            next: 0,
            stage: None,
            gpu: GpuLoad::new(ctx),
            live: Arc::default(),
            last_tick_at: None,
            failures: 0,
            done: false,
        }
    }

    /// Logs how `stage` went, and counts a failure.
    fn finish(&mut self, stage: &Stage, verdict: Result<String, String>) {
        let elapsed = stage.started_at.elapsed();
        let (mark, detail) = match verdict {
            Ok(detail) => ("PASS", detail),
            Err(detail) => {
                self.failures += 1;
                ("FAIL", detail)
            }
        };
        log::info!(
            "{mark} {}: {detail}; {} ticks, {:.1} ms, worst gap between ticks {:.1} ms",
            stage.name,
            stage.ticks,
            elapsed.as_secs_f64() * 1000.0,
            stage.worst_gap.as_secs_f64() * 1000.0,
        );
    }

    /// Starts the next stage, or ends the run once every stage has run.
    fn start_next(&mut self, ctx: &mut CartCtx<'_>) {
        self.stage = stages::start(self.next, ctx, &self.live);
        self.next += 1;
        if self.stage.is_none() {
            self.done = true;
            log::info!("thrasher: done, {} of {} stages failed", self.failures, self.next - 1);
            #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
            ctx.exit();
        }
    }

    /// Advances the stage being run by one tick. Returns it if it isn't
    /// finished.
    fn advance(&mut self, mut stage: Stage, ctx: &CartCtx<'_>) -> Option<Stage> {
        stage.ticks += 1;
        let verdict = match &mut stage.kind {
            Kind::Collect { handles, results, check } => {
                if !stages::collect_ready(handles, results, ctx) {
                    return Some(stage);
                }
                let results: Vec<_> = results.iter_mut().filter_map(Option::take).collect();
                check(&results, stage.ticks)
            }
            Kind::Cancel { handles, dropped_at } => {
                let Some(at) = *dropped_at else {
                    // A tick after the spawn: the jobs are mid-way. The time
                    // is taken first, so a quick cancellation can't beat it.
                    *dropped_at = Some(Instant::now());
                    handles.clear();
                    return Some(stage);
                };
                let live = self.live.count();
                if live == 0 {
                    let gone = self.live.last_gone().map_or(Duration::ZERO, |gone| gone.saturating_duration_since(at));
                    Ok(format!("the last job gone {:.2} ms after the handles dropped", gone.as_secs_f64() * 1000.0))
                } else if at.elapsed() > CANCEL_TIMEOUT {
                    Err(format!("{live} jobs still live {} s after their handles dropped", CANCEL_TIMEOUT.as_secs()))
                } else {
                    return Some(stage);
                }
            }
            Kind::Gpu(gpu) => match gpu.tick(ctx, &self.gpu) {
                Some(verdict) => verdict,
                None => return Some(stage),
            },
            #[cfg(feature = "busy-loop")]
            Kind::BusyLoop => {
                log::warn!("thrasher: busy-looping on a job just spawned; this hangs, and debug builds warn");
                let mut handle = ctx.spawn(|_| async {});
                let tick = ctx.tick();
                while matches!(handle.try_recv(tick), Err(geeb::jobs::RecvError::NotReady)) {}
                Ok("it returned, which it shouldn't".to_owned())
            }
        };
        self.finish(&stage, verdict);
        None
    }
}

impl Cart for Thrasher {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|ctx| Ok(Self::new(ctx))),
            config: CartConfig {
                window: WindowSettings {
                    title: "GEEB: load thrasher".to_owned(),
                    fullscreen: false,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, _dt: Duration) {
        let now = Instant::now();
        let gap = self.last_tick_at.map_or(Duration::ZERO, |last| now - last);
        self.last_tick_at = Some(now);
        if self.done {
            return;
        }

        let Some(mut stage) = self.stage.take() else {
            self.start_next(ctx);
            return;
        };
        stage.worst_gap = stage.worst_gap.max(gap);
        self.stage = self.advance(stage, ctx);
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        let colour = match (self.done, self.failures) {
            (false, _) => RUNNING,
            (true, 0) => PASSED,
            (true, _) => FAILED,
        };
        if let Some(Stage { kind: Kind::Gpu(gpu), .. }) = &self.stage {
            self.gpu.draw(ctx, colour, gpu.iterations());
            return;
        }
        let view = ctx.framebuffer();
        drop(ctx.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(colour), store: wgpu::StoreOp::Store },
            })],
            ..wgpu::RenderPassDescriptor::default()
        }));
    }
}

geeb_main!(Thrasher, "moe", "notvery", "geeb-thrasher");
