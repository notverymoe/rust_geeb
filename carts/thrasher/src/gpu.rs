//! The GPU stage: whether jobs make frames later when the GPU is what they
//! wait for.
//!
//! On web, jobs run in what the cart leaves of the main thread's time, which
//! is most of a frame that only the GPU fills. The stage finds how much work
//! fills one here, by doubling a shader's loop until frames come late and then
//! halving the gap. Then it compares frames with nothing else running to
//! frames beside jobs that never finish, twice: with the GPU just short of
//! filling the frame, and with it overfull.
//!
//! Frames are timed by when the GPU finishes them. Ticks don't tell: Chrome
//! keeps them coming at the display's rate while frames pile up behind a slow
//! GPU.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use geeb::{
    CartCtx,
    jobs::{JobHandle, yield_if_due},
    time::{Duration, Instant},
    wgpu::{self, util::DeviceExt},
};

use crate::stages::{Outcome, STEP, spin};

/// How many frames each measurement takes.
const FRAMES: usize = 60;

/// How many each step of the search takes.
const SEARCH_FRAMES: usize = 16;

/// How many are let go before those, which can be from before the step.
const SETTLE_FRAMES: usize = 6;

/// How many the GPU may still have to do when a step starts. It's sent nothing
/// more until then, so that no step pays for the last one's.
const MOST_WAITING: usize = 3;

/// How many times the search halves the gap.
const HALVINGS: u32 = 5;

/// The longest loop tried. No GPU gets through it in a frame.
const MOST_ITERATIONS: u32 = 1 << 20;

/// How many jobs run beside the frames.
const JOBS: usize = 8;

/// The frames the GPU has been sent.
#[derive(Default)]
struct Frames {
    /// How many it hasn't finished.
    waiting: usize,

    /// When it finished each of the others, since this was last emptied.
    done: Vec<Instant>,
}

/// Draws the shader that keeps the GPU busy.
pub(crate) struct GpuLoad {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    frames: Arc<Mutex<Frames>>,
}

fn lock(frames: &Mutex<Frames>) -> MutexGuard<'_, Frames> {
    frames.lock().unwrap_or_else(PoisonError::into_inner)
}

impl GpuLoad {
    pub(crate) fn new(ctx: &CartCtx<'_>) -> Self {
        let device = ctx.device();
        let shader = device.create_shader_module(wgpu::include_wgsl!("gpu.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GPU load"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(ctx.framebuffer().texture().format().into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        Self { pipeline, layout, frames: Arc::default() }
    }

    /// Fills the framebuffer with about `background`, taking this many
    /// iterations a pixel.
    pub(crate) fn draw(&self, ctx: &mut CartCtx<'_>, background: wgpu::Color, iterations: u32) {
        // It's told of the work sent so far, which is up to the last frame's.
        lock(&self.frames).waiting += 1;
        let frames = Arc::clone(&self.frames);
        ctx.queue().on_submitted_work_done(move || {
            let mut frames = lock(&frames);
            frames.waiting -= 1;
            frames.done.push(Instant::now());
        });

        let device = ctx.device();
        let colour =
            [background.r, background.g, background.b, background.a].map(|channel| (channel as f32).to_le_bytes());
        let mut contents = colour.concat();
        contents.extend(iterations.to_le_bytes());
        // A uniform's size is a whole number of its largest field's.
        contents.resize(32, 0);
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("GPU load"),
            contents: &contents,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GPU load"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let view = ctx.framebuffer();
        let mut pass = ctx.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GPU load"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(background), store: wgpu::StoreOp::Store },
            })],
            ..wgpu::RenderPassDescriptor::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The stage's state.
pub(crate) struct GpuStage {
    phase: Phase,

    /// The shader's iterations for this step.
    iterations: u32,

    /// Whether the GPU is still finishing the last step's frames.
    is_catching_up: bool,

    /// How long a frame is with nothing else on the GPU.
    usual: Duration,

    /// The most iterations that frames were on time with.
    on_time: u32,

    /// What each load came to, for the log.
    report: Vec<String>,
}

enum Phase {
    /// Seeing how long frames usually are.
    Usual,

    /// Doubling the load until frames come late.
    Doubling,

    /// Halving the gap between a load that's on time and one that's late.
    Halving { late: u32, left: u32 },

    /// Measuring a load with nothing else running.
    Alone(Load),

    /// Measuring it beside jobs that never finish, after so much alone.
    /// Dropping their handles cancels them.
    WithJobs { load: Load, alone: Summary, _jobs: Vec<JobHandle<Outcome>> },
}

/// How full the GPU is, against the load found to fill a frame.
#[derive(Debug, Clone, Copy)]
enum Load {
    NearlyFull,
    Overfull,
}

/// How far apart the GPU finished frames.
#[derive(Debug, Clone, Copy)]
struct Summary {
    /// On average, since on web the page only hears of a frame once its thread
    /// is free, which evens out over several.
    average: Duration,
    median: Duration,
    worst: Duration,
}

impl GpuStage {
    pub(crate) const fn new() -> Self {
        Self {
            phase: Phase::Usual,
            iterations: 0,
            is_catching_up: true,
            usual: Duration::ZERO,
            on_time: 0,
            report: Vec::new(),
        }
    }

    /// Returns the shader's iterations for the next frame.
    pub(crate) const fn iterations(&self) -> u32 {
        if self.is_catching_up { 0 } else { self.iterations }
    }

    /// Advances the stage by a tick. Returns its verdict once it's done.
    pub(crate) fn tick(&mut self, ctx: &CartCtx<'_>, gpu: &GpuLoad) -> Option<Result<String, String>> {
        let mut frames = lock(&gpu.frames);
        if self.is_catching_up {
            self.is_catching_up = frames.waiting > MOST_WAITING;
            frames.done.clear();
            return None;
        }
        let needed = if matches!(self.phase, Phase::Doubling | Phase::Halving { .. }) { SEARCH_FRAMES } else { FRAMES };
        if frames.done.len() <= SETTLE_FRAMES + needed {
            return None;
        }
        let summary = summarize(&frames.done[SETTLE_FRAMES..]);
        drop(frames);
        self.is_catching_up = true;
        // By the median, since a browser's own hiccup would tip an average.
        let is_late = summary.median > self.usual * 6 / 5;

        match std::mem::replace(&mut self.phase, Phase::Usual) {
            Phase::Usual => {
                self.usual = summary.median;
                self.iterations = 16;
                self.phase = Phase::Doubling;
            }
            Phase::Doubling if is_late => self.halve(self.iterations, HALVINGS),
            Phase::Doubling if self.iterations >= MOST_ITERATIONS => {
                return Some(Err(format!("frames stayed on time with {} iterations a pixel", self.iterations)));
            }
            Phase::Doubling => {
                self.on_time = self.iterations;
                self.iterations *= 2;
                self.phase = Phase::Doubling;
            }
            Phase::Halving { late, left } => {
                let late = if is_late { self.iterations } else { late };
                if !is_late {
                    self.on_time = self.iterations;
                }
                self.halve(late, left - 1);
            }
            Phase::Alone(load) => {
                let jobs = (0..JOBS).map(|_| busy_job(ctx)).collect();
                self.phase = Phase::WithJobs { load, alone: summary, _jobs: jobs };
            }
            Phase::WithJobs { load, alone, .. } => {
                self.report.push(format!("{load:?}: {} alone and {} with jobs", describe(alone), describe(summary)));
                if summary.average > alone.average * 6 / 5 {
                    return Some(Err(self.report.join("; ")));
                }
                match load {
                    Load::NearlyFull => self.measure(Load::Overfull),
                    Load::Overfull => return Some(Ok(self.report.join("; "))),
                }
            }
        }
        None
    }

    /// Tries a load between the one that's on time and `late`, or measures once
    /// there are no tries `left`.
    fn halve(&mut self, late: u32, left: u32) {
        if left == 0 {
            self.measure(Load::NearlyFull);
        } else {
            self.iterations = self.on_time.midpoint(late);
            self.phase = Phase::Halving { late, left };
        }
    }

    fn measure(&mut self, load: Load) {
        self.iterations = match load {
            // What's on time can already be a fifth over.
            Load::NearlyFull => self.on_time * 3 / 4,
            Load::Overfull => self.on_time * 5 / 4,
        };
        self.phase = Phase::Alone(load);
    }
}

/// Spawns a job that always has more work, in steps with a yield between.
fn busy_job(ctx: &CartCtx<'_>) -> JobHandle<Outcome> {
    ctx.spawn(|_| async {
        loop {
            spin(STEP);
            yield_if_due().await;
        }
    })
}

fn summarize(done: &[Instant]) -> Summary {
    let mut gaps: Vec<_> = done.windows(2).map(|pair| pair[1] - pair[0]).collect();
    gaps.sort_unstable();
    let average = gaps.iter().sum::<Duration>() / gaps.len() as u32;
    Summary { average, median: gaps[gaps.len() / 2], worst: gaps[gaps.len() - 1] }
}

fn describe(summary: Summary) -> String {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    format!("{:.1} ms a frame ({:.1} at worst)", ms(summary.average), ms(summary.worst))
}
