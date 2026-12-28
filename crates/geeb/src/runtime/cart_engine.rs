//! The cart and what runs it: its lifecycle, the virtual framebuffer, and
//! the timing of its ticks.

use std::error::Error;

use crate::jobs::CartJobs;
use geeb_core_files::Files;
use geeb_core_input::InputManager;
use geeb_core_wgpu::{Frame, FramebufferSizing, GpuState, Presenter};
use glam::DVec2;

use crate::{
    Cart, CartCtx, CartEvent, CartInit,
    cart::Requests,
    runtime::{frame_timing::FrameTiming, perfmon::PerfMon, tick_clock::TickClock},
    time::{Duration, Timestamp},
};

/// Where the cart is in its lifecycle.
#[derive(Debug)]
pub(crate) enum CartState<T: Cart, F> {
    /// The cart hasn't been created yet. `F` creates it once the GPU is ready.
    NotReady(F),

    /// The cart exists and runs.
    Running(T),

    /// Init failed, so the cart never runs. Also the placeholder while init
    /// runs, since init takes the closure out of `NotReady`.
    Failed,
}

/// The cart, its framebuffer and its timing: everything that runs the cart,
/// apart from the window and the GPU.
///
/// This is its own struct so the runtime can run the cart while a [`Frame`]
/// borrows the GPU context mutably. The two are different fields of the
/// runtime, so their borrows don't overlap.
pub(crate) struct CartEngine<T: Cart> {
    /// The cart, or the function that creates it.
    state: CartState<T, Box<CartInit<T>>>,

    /// The virtual framebuffer and the pass that presents it, created with
    /// the cart.
    presenter: Option<Presenter>,

    /// How the framebuffer is sized when the presenter is created. Later
    /// changes go to the presenter.
    sizing: FramebufferSizing,

    /// Decides which runs tick, measures `dt`, and schedules the fallback
    /// tick.
    timer: TickClock,

    /// The `dt` every tick gets in place of the measured one, if a fixed
    /// rate was requested.
    #[cfg(feature = "diagnostics")]
    fixed_dt: Option<Duration>,

    /// The sum of every tick's `dt` so far, which the input script's times
    /// count.
    #[cfg(feature = "diagnostics")]
    game_time: Duration,

    /// Events for the cart, delivered at the start of the next run that
    /// calls it, in order.
    pending_events: Vec<CartEvent>,
}

/// Why the cart couldn't be started.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CartStartError {
    /// The cart is already running. This means a bug in the runtime.
    #[error("cart was already initialized, cannot reinitialize")]
    AlreadyInitialized,

    /// Init already failed, so the cart can't be started. This means a bug
    /// in the runtime.
    #[error("cart already failed to initialize")]
    AlreadyFailed,

    /// The cart's init returned an error, which is this error's source.
    #[error("cart encountered an error during initialization")]
    InitFailed(#[from] Box<dyn Error>),
}

impl<T: Cart> CartEngine<T> {
    /// Creates the engine for a cart that hasn't been created yet.
    ///
    /// `min_dt` is the shortest interval between ticks. `max_dt` is the
    /// largest `dt`, and the fallback tick's interval. `sizing` is how the
    /// framebuffer starts.
    pub(crate) fn new(
        state: CartState<T, Box<CartInit<T>>>,
        min_dt: Duration,
        max_dt: Duration,
        sizing: FramebufferSizing,
    ) -> Self {
        Self {
            state,
            presenter: None,
            sizing,
            timer: TickClock::new(min_dt, max_dt),
            #[cfg(feature = "diagnostics")]
            fixed_dt: None,
            #[cfg(feature = "diagnostics")]
            game_time: Duration::ZERO,
            pending_events: Vec::new(),
        }
    }

    /// Queues `event` for the start of the next run that calls the cart,
    /// after any framebuffer replacement's.
    #[cfg(feature = "capture")]
    pub(crate) fn push_event(&mut self, event: CartEvent) {
        self.pending_events.push(event);
    }

    /// Records a capture of `target` after everything submitted so far, and
    /// submits it, or returns `None` if the cart isn't running yet.
    ///
    /// `surface` is the surface's size in physical pixels.
    #[cfg(feature = "capture")]
    pub(crate) fn record_capture(
        &mut self,
        gpu: &GpuState,
        target: geeb_core_wgpu::CaptureTarget,
        surface: (u32, u32),
    ) -> Option<geeb_core_wgpu::CaptureReadback> {
        let presenter = self.presenter.as_mut()?;
        let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let readback = presenter.record_capture(gpu.device(), &mut encoder, target, surface);
        gpu.queue().submit([encoder.finish()]);
        Some(readback)
    }

    /// Returns the sum of every tick's `dt` so far: the game time at which
    /// the next tick starts.
    #[cfg(feature = "diagnostics")]
    pub(crate) const fn game_time(&self) -> Duration {
        self.game_time
    }

    /// Gives every tick `fixed_dt` in place of the measured `dt`, or the
    /// measured one again for `None`. Which runs tick doesn't change.
    #[cfg(feature = "diagnostics")]
    pub(crate) const fn set_fixed_dt(&mut self, fixed_dt: Option<Duration>) {
        self.fixed_dt = fixed_dt;
    }

    /// Changes how the framebuffer is sized, from the next run. Before the
    /// cart exists, it changes how the framebuffer starts.
    pub(crate) fn set_framebuffer_sizing(&mut self, sizing: FramebufferSizing) {
        self.sizing = sizing;
        if let Some(presenter) = &mut self.presenter {
            presenter.set_sizing(sizing);
        }
    }

    /// Creates the presenter and its framebuffer, runs the cart's init,
    /// submits init's work, and returns the requests init made.
    ///
    /// The framebuffer is `Rgba16Float`, sized by the configured sizing for a
    /// surface of `surface` physical pixels. The presenter
    /// is prepared before init runs, as at the start of every run, so init
    /// sees the framebuffer in the same state as any other callback does.
    ///
    /// The timer is reset once init returns, so the first `dt` doesn't
    /// include the time init took.
    ///
    /// # Errors
    ///
    /// Returns [`CartStartError::InitFailed`] if init fails, after which the
    /// cart can't be started again. The other variants mean the cart wasn't
    /// waiting to be created.
    pub(crate) fn init(
        &mut self,
        gpu: &GpuState,
        surface: (u32, u32),
        perf_mon: &PerfMon,
        frame_timing: &FrameTiming,
        input_manager: &mut InputManager,
        files: &Files,
        jobs: &mut CartJobs,
    ) -> Result<Requests, CartStartError> {
        let init = match std::mem::replace(&mut self.state, CartState::Failed) {
            CartState::NotReady(init) => init,
            CartState::Running(cart) => {
                self.state = CartState::Running(cart);
                return Err(CartStartError::AlreadyInitialized);
            }
            CartState::Failed => return Err(CartStartError::AlreadyFailed),
        };

        let mut presenter = Presenter::new(gpu.device(), self.sizing, surface, wgpu::TextureFormat::Rgba16Float);
        presenter.prepare(gpu.device(), None);
        // NOTE we elide the "reconfigure" here, since the cart has never seen it anyway

        let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut requests = Requests::default();
        self.state = CartState::Running(init(&mut CartCtx::new(
            &mut requests,
            gpu,
            &mut encoder,
            presenter.framebuffer().view(),
            perf_mon,
            false,
            frame_timing,
            input_manager,
            files,
            jobs,
        ))?);
        self.presenter = Some(presenter);
        self.timer.reset_at(Timestamp::now_fallback());
        gpu.queue().submit([encoder.finish()]);
        Ok(requests)
    }

    /// Runs the cart once, submits its work, and returns the requests it
    /// made.
    ///
    /// `ran_at` is the run's time: [`Timestamp::for_redraw`] on a redraw,
    /// and [`Timestamp::now_fallback`] on the fallback tick. `frame` is the
    /// acquired surface texture on a redraw, and `None` on the fallback
    /// tick. The [`TickClock`] decides whether the run ticks. A
    /// redraw calls `tick` and then `draw`, but skips `tick` when it follows
    /// an undrawn fallback tick, or when it starts less than `min_dt` after
    /// the last tick. The fallback tick only calls `tick`, unless it starts
    /// within `min_dt` of the last tick, in which case nothing runs.
    ///
    /// Before the cart is called, the presenter is prepared for the run,
    /// which applies any pending framebuffer replacement. No encoder is open
    /// at that point, so nothing unsubmitted refers to the old texture. A run
    /// that calls nothing doesn't prepare, so a replacement and the run that
    /// first sees it always coincide. When the framebuffer was replaced, the
    /// cart gets [`CartEvent::FramebufferReconfigured`] first, in the same
    /// encoder, before `tick` and `draw`.
    ///
    /// A redraw also records the present pass into the same submit, but
    /// doesn't present: the caller does that once this returns.
    ///
    /// Returns `None`, without calling the cart, if the cart isn't running,
    /// or if the run neither ticks nor draws.
    pub(crate) fn run(
        &mut self,
        ran_at: Timestamp,
        gpu: &GpuState,
        frame: Option<&Frame<'_>>,
        perf_mon: &PerfMon,
        frame_timing: &FrameTiming,
        input_manager: &mut InputManager,
        files: &Files,
        jobs: &mut CartJobs,
    ) -> Option<Requests> {
        let (CartState::Running(cart), Some(presenter)) = (&mut self.state, &mut self.presenter) else {
            return None;
        };

        let dt = self.timer.begin_run_at(ran_at, frame.is_some());
        #[cfg(feature = "diagnostics")]
        let dt = crate::runtime::diagnostics::game_dt(dt, self.fixed_dt, &mut self.game_time);

        // Check if we actually run anything, otherwise return
        if dt.is_none() && frame.is_none() {
            return None;
        }

        let reconfigured = presenter.prepare(gpu.device(), frame);

        if let Some(dt) = dt {
            let size = presenter.framebuffer().texture().size();
            input_manager.integrate(dt, DVec2::new(size.width.into(), size.height.into()));
        }
        let mut requests = Requests::default();
        let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

        let mut ctx = CartCtx::new(
            &mut requests,
            gpu,
            &mut encoder,
            presenter.framebuffer().view(),
            perf_mon,
            frame.is_some(),
            frame_timing,
            input_manager,
            files,
            jobs,
        );

        if frame.is_some() {
            // Before the cart runs, since jobs on web get what it leaves of
            // the frame.
            ctx.jobs.frame_started();
        }
        if reconfigured {
            ctx.jobs.raise_pending_panic();
            cart.event(&mut ctx, CartEvent::FramebufferReconfigured);
        }
        for event in self.pending_events.drain(..) {
            ctx.jobs.raise_pending_panic();
            cart.event(&mut ctx, event);
        }
        if let Some(dt) = dt {
            ctx.jobs.raise_pending_panic();
            ctx.jobs.advance_tick();
            cart.tick(&mut ctx, dt);
        }
        if let Some(frame) = frame {
            ctx.jobs.raise_pending_panic();
            cart.draw(&mut ctx);
            presenter.record(&mut encoder, frame);
        }

        gpu.queue().submit([encoder.finish()]);

        Some(requests)
    }

    /// Returns when the fallback tick is due while the cart is running, and
    /// `None` otherwise, when the event loop should wait for events.
    pub(crate) fn run_deadline(&self) -> Option<Timestamp> {
        self.is_running().then_some(self.timer.deadline())
    }

    /// Returns whether the cart is waiting to be created.
    ///
    /// A cart whose init failed isn't running either, but returns `false`.
    pub(crate) const fn is_awaiting_init(&self) -> bool {
        matches!(self.state, CartState::NotReady(_))
    }

    /// Returns whether the cart has been created.
    pub(crate) const fn is_running(&self) -> bool {
        matches!(self.state, CartState::Running(_))
    }

    /// Returns whether the cart is running and no run has started for
    /// `max_dt`, so the fallback tick is due.
    pub(crate) fn is_tick_due(&self) -> bool {
        self.is_running() && self.timer.tick_due()
    }

    /// Returns the largest `dt`, which is also the fallback tick's interval.
    #[must_use]
    pub(crate) const fn max_dt(&self) -> Duration {
        self.timer.max_dt()
    }
}
