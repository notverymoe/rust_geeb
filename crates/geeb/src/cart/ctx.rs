//! [`CartCtx`], what a cart reaches during a callback, and the requests it
//! collects for the runtime to apply.

use std::time::Duration;

use geeb_core_files::Files;
use geeb_core_input::{Controller, InputManager, ModularMode};
use geeb_core_jobs::{JobHandle, Tick};
use geeb_core_wgpu::{FramebufferSizing, GpuState};

use crate::{
    jobs::{CartJobs, JobCtx},
    runtime::{RequestEvent, frame_timing::FrameTiming, perfmon::PerfMon},
};

#[cfg(feature = "diagnostics")]
use crate::runtime::diagnostics::Diagnostic;

/// What the cart asked for during one callback.
///
/// Each context collects requests into one of these, and the runtime applies
/// them once the callback returns, so nothing changes under the cart while it
/// runs.
#[derive(Debug, Default)]
pub(crate) struct Requests(Vec<RequestEvent>);

impl Requests {
    pub(crate) fn into_iter(self) -> impl Iterator<Item = RequestEvent> {
        self.0.into_iter()
    }

    pub(crate) fn push(&mut self, event: RequestEvent) {
        self.0.push(event);
    }
}

/// What a cart can reach during a callback: the GPU, the encoder GEEB
/// submits, the virtual framebuffer, and requests to GEEB.
///
/// The same context serves every callback: init,
/// [`Cart::event`](crate::Cart::event), [`Cart::tick`](crate::Cart::tick) and
/// [`Cart::draw`](crate::Cart::draw). Each callback gets its own encoder, and
/// GEEB submits it once the callback returns, so uploads and GPU work can
/// happen in any of them. Requests, such as [`exit`](Self::exit), take
/// effect once the callback returns.
#[derive(Debug)]
pub struct CartCtx<'a> {
    /// Where the cart's requests are collected.
    pub(crate) requests: &'a mut Requests,

    /// The GPU the run's work is recorded for.
    pub(crate) gpu: &'a GpuState,

    /// The encoder for this run's work, which GEEB submits.
    pub(crate) encoder: &'a mut wgpu::CommandEncoder,

    /// The virtual framebuffer the cart renders into.
    pub(crate) framebuffer: &'a wgpu::TextureView,

    /// The frame-time statistics, kept by the runtime.
    pub(crate) perf_mon: &'a PerfMon,

    /// The input manager, which holds each player's controller.
    pub(crate) input_manager: &'a InputManager,

    /// The cart's files, owned by the runtime.
    pub(crate) files: &'a Files,

    /// The cart's jobs, owned by the runtime, which advances their tick and
    /// raises their panics between callbacks.
    pub(crate) jobs: &'a mut CartJobs,

    /// Whether this run draws: a surface texture has been acquired, and
    /// `draw` is called.
    #[cfg(feature = "diagnostics")]
    pub(crate) drawn_tick: bool,

    /// The timing of the frame being drawn and the last one presented.
    #[cfg(feature = "diagnostics")]
    pub(crate) frame_timing: &'a FrameTiming,
}

impl<'a> CartCtx<'a> {
    /// Creates the context for one callback.
    ///
    /// `drawn_tick` is whether the run draws, and `frame_timing` the
    /// runtime's frame timing. Both are only kept with the `diagnostics`
    /// feature.
    pub(crate) const fn new(
        requests: &'a mut Requests,
        gpu: &'a GpuState,
        encoder: &'a mut wgpu::CommandEncoder,
        framebuffer: &'a wgpu::TextureView,
        perf_mon: &'a PerfMon,
        drawn_tick: bool,
        frame_timing: &'a FrameTiming,
        input_manager: &'a InputManager,
        files: &'a Files,
        jobs: &'a mut CartJobs,
    ) -> Self {
        #[cfg(not(feature = "diagnostics"))]
        {
            let _ = drawn_tick;
            let _ = frame_timing;
        }

        Self {
            requests,
            gpu,
            encoder,
            framebuffer,
            perf_mon,
            input_manager,
            files,
            jobs,
            #[cfg(feature = "diagnostics")]
            drawn_tick,
            #[cfg(feature = "diagnostics")]
            frame_timing,
        }
    }
}

impl<'a> CartCtx<'a> {
    /// Returns the adapter the device was opened on.
    #[must_use]
    pub const fn adapter(&self) -> &'a wgpu::Adapter {
        self.gpu.adapter()
    }

    /// Returns the device to create GPU resources on.
    #[must_use]
    pub const fn device(&self) -> &'a wgpu::Device {
        self.gpu.device()
    }

    /// Returns the queue to write buffers and textures through.
    ///
    /// Writes through the queue happen before the run's encoder is
    /// submitted, whenever in the run they're made.
    #[must_use]
    pub const fn queue(&self) -> &'a wgpu::Queue {
        self.gpu.queue()
    }

    /// Returns a view of the virtual framebuffer to render into.
    ///
    /// The framebuffer is an `Rgba16Float` texture in display-referred linear
    /// light, where 1.0 is paper white. Its size comes from the
    /// [`FramebufferSizing`]: a fixed
    /// 640×360 by default. GEEB never clears it, so its contents carry over
    /// from the previous draw.
    ///
    /// It can be rendered into, sampled, and copied into: for a copy, the
    /// view's [`texture`](wgpu::TextureView::texture) is the destination. It
    /// survives surface loss, and is only replaced when GEEB reconfigures
    /// the framebuffer, which sends
    /// [`CartEvent::FramebufferReconfigured`](crate::CartEvent::FramebufferReconfigured).
    /// A clone of the view kept past that refers to a destroyed texture, so
    /// take the view again each callback rather than keeping it.
    ///
    /// The returned view isn't tied to this borrow of the context, so it can
    /// be held while [`encoder`](Self::encoder) borrows the context mutably.
    /// Take the view first, then the encoder.
    #[must_use]
    pub const fn framebuffer(&self) -> &'a wgpu::TextureView {
        self.framebuffer
    }

    /// Returns the encoder to record this run's work into.
    ///
    /// GEEB submits the encoder once the callback returns, whether or not the
    /// run draws. When it draws, GEEB records its present pass after the
    /// cart's work. Work recorded on a run that doesn't draw is still carried
    /// out, but never presented.
    #[must_use]
    pub const fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder
    }

    /// Returns whether the game has focus: the window focused and the pointer
    /// grabbed, the same for every player.
    ///
    /// It's the only focus signal, with no event for its changes: poll it
    /// and pause as the cart sees fit. While it's `false`, every player's
    /// controller is released and reads as idle, and input is ignored until
    /// focus returns. Losing either the window or the grab loses it. In the
    /// focused window, a click or a press of a face button, d-pad direction,
    /// stick click, Select or Start retakes the grab; keys, shoulders,
    /// triggers and the home button never do.
    #[must_use]
    pub const fn has_focus(&self) -> bool {
        self.input_manager.has_focus()
    }

    /// Returns player `index`'s controller as of this run's tick, or `None`
    /// if there's no such player.
    ///
    /// Every device drives player 0 for now. On a run that doesn't tick, it's
    /// the previous tick's controller, so its press and release counts have
    /// already been read; read input in `tick`.
    #[must_use]
    pub fn controller_for(&self, index: usize) -> Option<&Controller> {
        self.input_manager.controller_for(index)
    }

    /// Returns every raw input event this tick covers, in arrival order:
    /// everything received since the previous tick, before bindings and
    /// focus, from every device.
    ///
    /// This is for debug controls, so they can use any key or button without
    /// taking one from the player's layout. Game code reads
    /// [`controller_for`](Self::controller_for) instead. Since focus isn't
    /// applied, check [`has_focus`](Self::has_focus) where it matters: pads
    /// keep reporting while the window is unfocused. During a scripted run,
    /// these are the script's events.
    ///
    /// Meaningful in: tick. On a run that doesn't tick, it's the previous
    /// tick's events.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub fn raw_input(&self) -> &[geeb_core_input::backend::BackendEvent] {
        self.input_manager.raw_events()
    }

    /// Asks for player `player`'s right analog to read in `mode`, applied
    /// once this run ends, so the next tick's snapshot is the first in it.
    ///
    /// Every player starts in [`ModularMode::Tilt`]. Every request centres
    /// Cursor, even while already in Cursor, so request a mode once rather
    /// than every tick. A request for a player that doesn't exist is
    /// ignored, with a warning.
    pub fn request_right_stick_mode(&mut self, mode: ModularMode, player: usize) {
        self.requests.push(RequestEvent::ChangeRightStickMode(mode, player));
    }

    /// Asks for the framebuffer to be sized by `sizing` from now on, applied
    /// once this run ends.
    ///
    /// A change of size replaces the framebuffer at the start of a later
    /// run, which sends
    /// [`CartEvent::FramebufferReconfigured`](crate::CartEvent::FramebufferReconfigured)
    /// first: at the next run for a fixed size, and at the next drawn run
    /// for a window size, which needs the surface's. A window-sized
    /// framebuffer then follows every resize the same way. The present's
    /// scaling and filtering switch at that same run.
    pub fn request_framebuffer_sizing(&mut self, sizing: FramebufferSizing) {
        self.requests.push(RequestEvent::SetFramebufferSizing(sizing));
    }

    /// Asks for a capture of `target`, saved as a PNG under `name`, taken
    /// once this run ends.
    ///
    /// The image shows what the run drew: the framebuffer at its own size,
    /// or the surface as presented, scaled and letterboxed. It's encoded to
    /// sRGB as the present encodes it. The cart never gets the pixels.
    /// Natively, GEEB writes `name` with `.png` into `GEEB_CAPTURE_DIR`, or
    /// `captures` in the working directory, adding a number if that file
    /// already exists; on web it starts a download. Only `name`'s final path
    /// component is used.
    ///
    /// [`CartEvent::CaptureFinished`](crate::CartEvent::CaptureFinished)
    /// follows a few runs later, with the file's name or the error, so a
    /// scripted capture can step on and exit.
    ///
    /// Needs `geeb`'s `capture` feature, which is off by default since its
    /// PNG encoder adds to every build that has it.
    #[cfg(feature = "capture")]
    pub fn request_capture(&mut self, target: crate::CaptureTarget, name: impl Into<String>) {
        self.requests.push(RequestEvent::Capture(target, name.into()));
    }

    /// Returns the frame-time statistics: the average time between recent
    /// frames.
    ///
    /// It's there in every build, for frame-time readouts and performance
    /// overlays. In `tick` and `draw` it already includes the frame being
    /// drawn. Game logic should use `dt` instead.
    #[must_use]
    pub const fn perf_mon(&self) -> &PerfMon {
        self.perf_mon
    }

    /// Returns the cart's files: `/data/` and `/save/`, and its NVRAM.
    ///
    /// Reads and writes return futures that own what they need, so they can
    /// outlive this callback: await them in a job, started with
    /// [`spawn`](Self::spawn), whose context lends these files too.
    #[must_use]
    pub const fn files(&self) -> &'a Files {
        self.files
    }

    /// Returns the current tick, which a job's handle takes to tell whether
    /// its result may show yet.
    ///
    /// It advances once per tick, the fallback tick included, and not on
    /// redraws that only draw. It's `Copy` and ordered, and only GEEB makes
    /// one, so a cart can keep it as a compact key, such as when a level was
    /// last loaded.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.jobs.tick()
    }

    /// Sets the least time jobs get each frame on web while the page is
    /// visible, however full the cart's frames are. Natively it does nothing,
    /// since jobs run on worker threads.
    ///
    /// Jobs already get most of what the cart leaves of each frame, so most
    /// carts never need this. A cart that fills its frames can raise it
    /// behind a loading screen and lower it again in play. It applies from
    /// the current frame on; the starting value is
    /// [`JobsSettings::min_budget`](crate::jobs::JobsSettings::min_budget).
    pub fn set_job_min_budget(&self, min_budget: Duration) {
        self.jobs.set_min_budget(min_budget);
    }

    /// Starts a job: async work, such as loading a level or decoding a
    /// texture, that runs while the cart carries on. Natively it runs on
    /// worker threads; on web, on the main thread between frames, in most of
    /// what the cart leaves of each and for at least
    /// [`JobsSettings::min_budget`](crate::jobs::JobsSettings::min_budget).
    ///
    /// `job` is given a [`JobCtx`] and returns the job's future. The context
    /// lends the cart's files, as `ctx.files()`, so a job can read what an
    /// earlier read named. Jobs are `Send + 'static`, so they can't borrow
    /// cart state: move in what else they need. An `Rc`, or a `RefCell`
    /// borrow, held across an `.await` makes the future non-`Send`, and the
    /// compiler's error points at the await.
    ///
    /// Poll the returned handle in later callbacks with
    /// [`JobHandle::try_recv`] and [`tick`](Self::tick). Its result shows
    /// from the tick after this one, on every platform. Dropping the handle
    /// cancels the job.
    ///
    /// Never wait for a job inside a callback. On web the job can't run
    /// until the callback returns, so the page hangs; and since results show
    /// from the next tick, waiting in this one hangs natively too. Debug
    /// builds warn when a handle is polled many times within one tick.
    pub fn spawn<T, F>(&self, job: impl FnOnce(JobCtx) -> F) -> JobHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        self.jobs.spawn(job)
    }

    /// Starts a job as [`spawn`](Self::spawn) does, whose closure also returns
    /// something for the cart, before the job has run: such as the receiving
    /// end of a channel, for a job that has something to give before it's
    /// done.
    ///
    /// The closure runs before this returns, as it does for `spawn`, so it can
    /// borrow cart state. Only its future runs as the job, and can't.
    ///
    /// ```ignore
    /// let (progress, job) = ctx.spawn_with(|job| {
    ///     let (sender, progress) = mpsc::channel();
    ///     (progress, load_level(job, sender))
    /// });
    /// ```
    ///
    /// What the job sends has no tick delay, unlike its result, so it can show
    /// in the tick the job was spawned in.
    pub fn spawn_with<R, T, F>(&self, job: impl FnOnce(JobCtx) -> (R, F)) -> (R, JobHandle<T>)
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        self.jobs.spawn_with(job)
    }

    /// Starts a job that there's no handle to, and returns what its closure
    /// gives besides the job's future, which is usually the receiving end of a
    /// channel.
    ///
    /// ```ignore
    /// let wall = ctx.spawn_detached(|job| load_streamed(Some(job.files()), descriptor));
    /// ```
    ///
    /// It's for jobs made to run this way: one that hands over all it has to
    /// say itself, errors included, since its future gives nothing, and that
    /// stops once nobody wants what it makes, such as when the receiver is
    /// dropped. Nothing else stops it but GEEB's exit, which cancels it
    /// wherever it is, so don't save anything in one that has to be saved. For
    /// anything else, use [`spawn`](Self::spawn), whose handle cancels the job
    /// when it's dropped.
    ///
    /// As with [`spawn_with`](Self::spawn_with), the closure runs before this
    /// returns, and what the job sends has no tick delay.
    pub fn spawn_detached<R, F>(&self, job: impl FnOnce(JobCtx) -> (R, F)) -> R
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.jobs.spawn_detached(job)
    }

    /// Returns whether this run draws. During
    /// [`Cart::tick`](crate::Cart::tick), `true` means
    /// [`Cart::draw`](crate::Cart::draw) follows in the same run, and `false`
    /// means this is the fallback tick.
    ///
    /// This is for diagnostic carts checking GEEB's loop. Game code shouldn't
    /// depend on it: prepare for drawing in `draw`, which runs whenever a
    /// frame can be shown.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub const fn drawn_tick(&self) -> bool {
        self.drawn_tick
    }

    /// Returns the timing of the frame being drawn and of the last one
    /// presented: when `RedrawRequested` arrived, when the acquire returned,
    /// and when the present was called and returned.
    ///
    /// [`FrameTiming::current`] is the frame this run draws, in both `tick`
    /// and `draw`, and `None` in init and on the fallback tick.
    /// [`FrameTiming::previous`] is the last frame that presented.
    ///
    /// This is for timing carts checking GEEB's loop. Game code shouldn't
    /// depend on it: `dt` already carries what a game needs.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub const fn frame_timing(&self) -> &FrameTiming {
        self.frame_timing
    }

    /// Asks GEEB to exit once this run ends.
    pub fn exit(&mut self) {
        self.requests.push(RequestEvent::Exit);
    }

    /// Queues a diagnostic, applied once this run's work has been submitted,
    /// and presented if the run draws.
    ///
    /// Diagnostics queued in one run are applied in the order they were
    /// queued.
    #[cfg(feature = "diagnostics")]
    pub fn queue_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.requests.push(RequestEvent::Diagnostic(diagnostic));
    }
}
