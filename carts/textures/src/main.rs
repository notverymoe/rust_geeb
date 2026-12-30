//! The texture loading cart: it loads a file of every format through `geeb-textures`, times each load, and shows the
//! texture it makes.
//!
//! It runs every case in [`cases`] in turn. A file that makes a texture is loaded [`LOADS`] times, and each is uploaded.
//! Others have to fail with the right error, or are dropped part-way, and their jobs have to go. The screen shows the
//! last texture, with its layers on the left and its mip levels on the right, on a background that's grey while the run
//! goes, then green if every case passed, or red.
//!
//! Each case logs a row of a table, and the run ends by logging the whole of it at once, for copying. The gaps are the
//! times between ticks, which show whether a load held up the frame: on web, jobs share the page's thread.
//!
//! After the run, left and right on the d-pad or left stick (1 to 4, or A and D) go through the cases one at a time, and
//! the south button (Space) runs them all again. With the `capture` feature, each texture's screen is saved as a PNG,
//! and the cart exits at the end.
//!
//! `make-data.py` makes the files, which are too large for git.

#![forbid(unsafe_code)]

mod cases;
mod load;
mod report;
mod show;

use std::sync::Arc;

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, FramebufferSizing, GraphicsSettings, WindowSettings},
    geeb_main,
    jobs::{JobHandle, RecvError},
    time::{Duration, Instant},
    wgpu,
};
use geeb_util_wgpu::TextureUpload;

use cases::{Case, Expected};
use load::{Loaded, Progress};
use report::{Description, Gaps, Sample};
use show::{Show, Shown};

/// How many times a file that makes a texture is loaded.
const LOADS: usize = 5;

/// How many ticks pass before each case with nothing loading, to see what gaps are usual.
const IDLE_TICKS: usize = 20;

/// How many ticks after an upload still count towards its load, since the GPU gets to it then.
const TICKS_AFTER_UPLOAD: u32 = 2;

/// How long a dropped job may take to go.
const DROP_TIMEOUT: Duration = Duration::from_secs(5);

/// The background while the run goes.
const RUNNING: wgpu::Color = wgpu::Color { r: 0.02, g: 0.02, b: 0.03, a: 1.0 };

/// The background once every case has passed.
const PASSED: wgpu::Color = wgpu::Color { r: 0.02, g: 0.2, b: 0.05, a: 1.0 };

/// The background once any case has failed.
const FAILED: wgpu::Color = wgpu::Color { r: 0.4, g: 0.02, b: 0.02, a: 1.0 };

/// The cart: the case being run, and what the run has come to.
struct Textures {
    show: Show,
    cases: Vec<Case>,

    /// The case being run, or the last one that was.
    index: usize,
    stage: Stage,

    /// What the case has come to so far.
    samples: Vec<Sample>,
    description: Option<Description>,
    gaps: Gaps,

    /// The texture on the screen.
    shown: Option<Shown>,

    /// Whether every case is being run, rather than one that was picked.
    is_full_run: bool,

    /// The full run's table so far, and how many cases failed.
    table: String,
    failures: usize,

    last_tick_at: Option<Instant>,

    /// Which way the stick or d-pad was held at the last tick.
    held: i8,
}

/// What the case being run is doing.
enum Stage {
    /// Letting frames settle first.
    Idling,

    /// Waiting for a load.
    Loading { handle: JobHandle<Result<Loaded, String>>, progress: Arc<Progress> },

    /// Uploading a load, as much at each tick as one call does.
    Uploading { upload: Box<TextureUpload>, sample: Sample },

    /// Watching the frames just after an upload.
    Uploaded { ticks: u32 },

    /// Waiting for a dropped job to go.
    Dropped { at: Instant, progress: Arc<Progress> },

    /// Waiting for the screen to be saved.
    #[cfg(feature = "capture")]
    Capturing,

    /// Nothing, until a button is pressed.
    Finished,
}

impl Textures {
    fn new(ctx: &CartCtx<'_>) -> Self {
        let mut cart = Self {
            show: Show::new(ctx),
            cases: cases::all(),
            index: 0,
            stage: Stage::Finished,
            samples: Vec::new(),
            description: None,
            gaps: Gaps::default(),
            shown: None,
            is_full_run: true,
            table: String::new(),
            failures: 0,
            last_tick_at: None,
            held: 0,
        };
        cart.start_run();
        cart
    }

    /// Starts every case from the first.
    fn start_run(&mut self) {
        log::info!("textures: loading {} cases\n{}", self.cases.len(), report::heading());
        self.is_full_run = true;
        self.table = report::heading();
        self.failures = 0;
        self.start_case(0);
    }

    fn start_case(&mut self, index: usize) {
        self.index = index;
        self.samples.clear();
        self.description = None;
        self.gaps = Gaps::default();
        self.stage = Stage::Idling;
    }

    fn start_load(&self, ctx: &CartCtx<'_>) -> Stage {
        let progress = Arc::default();
        Stage::Loading { handle: load::start(ctx, self.cases[self.index], &progress), progress }
    }

    /// Advances the case by a tick, and returns what it does next.
    fn advance(&mut self, stage: Stage, ctx: &mut CartCtx<'_>) -> Stage {
        let case = self.cases[self.index];
        match stage {
            Stage::Idling if self.gaps.idle.len() < IDLE_TICKS => Stage::Idling,
            Stage::Idling => self.start_load(ctx),

            Stage::Loading { handle, progress } if case.expected == Expected::Dropped && progress.is_decoding() => {
                // The time is taken first, so a quick job can't beat it.
                let at = Instant::now();
                drop(handle);
                Stage::Dropped { at, progress }
            }
            Stage::Loading { mut handle, progress } => match handle.try_recv(ctx.tick()) {
                Err(RecvError::NotReady) => Stage::Loading { handle, progress },
                Err(error) => self.finish(Err(format!("its job gave nothing: {error:?}")), ctx),
                Ok(result) => self.loaded(case, result, ctx),
            },

            Stage::Uploading { upload, sample } => self.upload_next(upload, sample, ctx),
            Stage::Uploaded { ticks } if ticks < TICKS_AFTER_UPLOAD => Stage::Uploaded { ticks: ticks + 1 },
            Stage::Uploaded { .. } if self.samples.len() < LOADS => self.start_load(ctx),
            Stage::Uploaded { .. } => {
                let description = self.description.as_ref().expect("a texture was uploaded");
                let row = report::row(&case.name(), description, &self.samples, &self.gaps);
                self.finish(Ok(row), ctx)
            }

            Stage::Dropped { at, progress } => match progress.gone_at() {
                Some(gone_at) if gone_at < at => {
                    self.finish(Ok(format!("{}: it finished before it could be dropped", case.name())), ctx)
                }
                Some(gone_at) => {
                    let took = report::millis(gone_at - at);
                    self.finish(Ok(format!("{}: its job was gone {took:.1} ms later", case.name())), ctx)
                }
                None if at.elapsed() > DROP_TIMEOUT => self.finish(Err("its job never went".to_owned()), ctx),
                None => Stage::Dropped { at, progress },
            },

            #[cfg(feature = "capture")]
            Stage::Capturing => Stage::Capturing,
            Stage::Finished => Stage::Finished,
        }
    }

    /// Judges a load's result, and starts uploading the texture if it made one.
    fn loaded(&mut self, case: Case, result: Result<Loaded, String>, ctx: &mut CartCtx<'_>) -> Stage {
        match (result, case.expected) {
            (Ok(loaded), Expected::Texture(size)) if loaded.texture.size == size => {
                // Only one is on the GPU at a time.
                self.shown = None;
                self.description = Some(Description::from(&loaded));
                let Loaded { read, decode, texture, .. } = loaded;
                let started_at = Instant::now();
                let upload = texture.into_upload(ctx.device(), "shown texture").expect("the load gives whole levels");
                self.upload_next(Box::new(upload), Sample { read, decode, upload: started_at.elapsed() }, ctx)
            }
            (Ok(_), Expected::ErrorOrTexture(_)) => {
                self.finish(Ok(format!("{}: the browser didn't notice the damage", case.name())), ctx)
            }
            (Ok(loaded), expected) => self
                .finish(Err(format!("it made a texture of {:?}, rather than {expected:?}", loaded.texture.size)), ctx),
            (Err(error), Expected::Error(part) | Expected::ErrorOrTexture(part)) if error.contains(part) => {
                self.finish(Ok(format!("{}: refused, as it should be: {error}", case.name())), ctx)
            }
            (Err(error), _) => self.finish(Err(error), ctx),
        }
    }

    /// Uploads as much as one call does, which natively is all of it, and shows the texture once that's everything.
    fn upload_next(&mut self, mut upload: Box<TextureUpload>, mut sample: Sample, ctx: &CartCtx<'_>) -> Stage {
        let started_at = Instant::now();
        let is_finished = upload.write_next(ctx.queue(), usize::MAX).is_some();
        if is_finished {
            self.shown = Some(self.show.finish(ctx, &upload));
        }
        sample.upload += started_at.elapsed();
        if !is_finished {
            return Stage::Uploading { upload, sample };
        }
        self.samples.push(sample);
        Stage::Uploaded { ticks: 0 }
    }

    /// Logs what the case came to, and returns what to do after it.
    fn finish(&mut self, verdict: Result<String, String>, ctx: &mut CartCtx<'_>) -> Stage {
        let has_texture = !self.samples.is_empty() && verdict.is_ok();
        let row = match verdict {
            Ok(row) => format!("PASS {row}"),
            Err(problem) => {
                self.failures += usize::from(self.is_full_run);
                format!("FAIL {}: {problem}", self.cases[self.index].name())
            }
        };
        log::info!("{row}");
        if self.is_full_run {
            self.table.push('\n');
            self.table.push_str(&row);
        }

        #[cfg(feature = "capture")]
        if has_texture && self.is_full_run {
            ctx.request_capture(geeb::CaptureTarget::Framebuffer, format!("textures-{}", self.cases[self.index].file));
            return Stage::Capturing;
        }
        #[cfg(not(feature = "capture"))]
        let _ = has_texture;
        self.next(ctx)
    }

    /// Returns what to do after a case: the next one, if every case is being run.
    fn next(&mut self, ctx: &mut CartCtx<'_>) -> Stage {
        if self.is_full_run && self.index + 1 < self.cases.len() {
            self.start_case(self.index + 1);
            return Stage::Idling;
        }
        if self.is_full_run {
            let adapter = ctx.adapter().get_info();
            log::info!(
                "textures: done, {} of {} cases failed, on {:?} {:?} ({:?})\n{}",
                self.failures,
                self.cases.len(),
                adapter.name,
                adapter.device_type,
                adapter.backend,
                self.table
            );
            self.is_full_run = false;
            if cfg!(feature = "capture") {
                ctx.exit();
            }
        }
        Stage::Finished
    }

    /// Reads the controls, which only do something between runs.
    fn control(&mut self, ctx: &CartCtx<'_>) {
        let Some(controller) = ctx.controller_for(0) else { return };
        let is_held = |west: bool, east: bool| i8::from(east) - i8::from(west);
        let stick = controller.l_analog.state;
        let held = is_held(controller.dir.west.down || stick.west.down, controller.dir.east.down || stick.east.down);
        let step = if held == self.held { 0 } else { held };
        self.held = held;
        if !matches!(self.stage, Stage::Finished) {
            return;
        }
        if controller.face.south.presses > 0 {
            self.start_run();
        } else if step != 0 {
            let count = self.cases.len();
            self.start_case((self.index + count).wrapping_add_signed(step.into()) % count);
        }
    }
}

impl Cart for Textures {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|ctx| Ok(Self::new(ctx))),
            config: CartConfig {
                graphics: GraphicsSettings {
                    framebuffer: FramebufferSizing::Window { render_scale: 1.0 },
                    ..GraphicsSettings::default()
                },
                window: WindowSettings {
                    title: "GEEB: textures".to_owned(),
                    fullscreen: false,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    #[cfg(feature = "capture")]
    fn event(&mut self, ctx: &mut CartCtx<'_>, event: geeb::CartEvent) {
        if let geeb::CartEvent::CaptureFinished { .. } = event {
            self.stage = self.next(ctx);
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, _dt: Duration) {
        let now = Instant::now();
        if let Some(last) = self.last_tick_at.replace(now) {
            match self.stage {
                Stage::Idling => self.gaps.idle.push(now - last),
                Stage::Loading { .. } | Stage::Uploading { .. } | Stage::Uploaded { .. } => {
                    self.gaps.loading.push(now - last);
                }
                _ => {}
            }
        }
        self.control(ctx);
        let stage = std::mem::replace(&mut self.stage, Stage::Finished);
        self.stage = self.advance(stage, ctx);
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        let background = match (self.is_full_run, self.failures) {
            (true, _) => RUNNING,
            (false, 0) => PASSED,
            (false, _) => FAILED,
        };
        self.show.draw(ctx, background, self.shown.as_ref());
    }
}

geeb_main!(Textures, "moe", "notvery", "geeb-textures");
