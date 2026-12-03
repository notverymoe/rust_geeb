//! The winit application that owns the window and GPU and drives the cart.
//!
//! Every handler ends with `exit_if_failed`. The handlers that run cart code
//! start with `drain_wgpu`, and only run their body if nothing has failed. Fatal errors set `failed`
//! rather than returning early, so the exit check is never skipped.
//!
//! This file holds the [`Runtime`] and winit's handlers. The rest is split by
//! what it handles:
//!
//! - `redraw`: the frame loop, and the fallback tick;
//! - `surface`: the window, its surface, and wgpu's messages;
//! - `report`: fatal error reporting;
//! - `cart_engine`: the cart, its framebuffer and its timing;
//! - `tick_clock`: which runs tick, and each tick's `dt`;
//! - `wgpu_mailbox` and `async_mailbox`: delivering wgpu's results and
//!   messages to the event loop.

use geeb_core_wgpu::WgpuCtx;
use std::{cell::Cell, rc::Rc, sync::Arc};
use winit::{
    application::ApplicationHandler,
    error::EventLoopError,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    window::Window,
};

mod async_mailbox;
pub(crate) mod frame_timing;
pub(crate) mod perfmon;
pub(crate) mod tick_clock;
mod wgpu_mailbox;

mod cart_engine;
pub(crate) use cart_engine::CartState;

mod redraw;
mod report;
mod surface;

pub(crate) use report::report_fatal_err_with;

#[cfg(feature = "diagnostics")]
pub(crate) mod diagnostics;

use crate::{
    Cart,
    cart::{CartInit, CartReport, Requests},
    config::{CartConfig, WindowSettings},
    runtime::{cart_engine::CartEngine, frame_timing::FrameTiming, perfmon::PerfMon, wgpu_mailbox::WgpuMailbox},
    time::Timestamp,
};

/// The winit application that runs a cart.
pub(crate) struct Runtime<T: Cart> {
    /// The cart, its framebuffer and its timing. It's dropped first, so the
    /// cart's GPU resources go before the device and surface in `wgpu`.
    cart: CartEngine<T>,

    /// Whether a fatal error has been reported. Once set, every handler exits
    /// the event loop.
    failed: bool,

    /// The cart's callback for the first fatal error. It's shared with the
    /// entry point from [`geeb_main!`](crate::geeb_main), which reports errors
    /// from outside the event loop.
    report: Rc<Cell<CartReport>>,

    /// Wakes the event loop when the GPU request or a wgpu callback delivers
    /// something.
    proxy: EventLoopProxy,

    /// Receives the GPU request's result and wgpu's error and device-lost
    /// messages.
    mailbox: WgpuMailbox,

    /// The GPU and surface state.
    wgpu: WgpuCtx,

    /// The settings the window is created with.
    window_settings: WindowSettings,

    /// The window, created on the first `can_create_surfaces`.
    window: Option<Arc<dyn Window>>,

    /// The timing of the frame being drawn and the last one presented,
    /// marked by `on_redraw` and lent to every context.
    frame_timing: FrameTiming,

    /// The frame-time statistics, fed by each redraw that acquires and
    /// emptied by idle fallback ticks, and lent to every context.
    perf_mon: PerfMon,

    /// When the last present returned, on the tick clock's scale, so the
    /// fallback tick can tell an idle stretch from a hitch. `None` before
    /// the first present.
    last_present: Option<Timestamp>,

    /// Scenarios to run while the GPU request is pending.
    #[cfg(feature = "diagnostics")]
    startup_diagnostics: diagnostics::StartupDiagnostics,
}

impl<T: Cart + 'static> Runtime<T> {
    /// Creates the event loop and runs the cart on it until GEEB exits.
    ///
    /// Fatal errors inside the event loop are reported through `report` and
    /// end the loop, so they don't appear in the result.
    ///
    /// # Errors
    ///
    /// Returns an error if the event loop can't be created or run.
    pub(crate) fn start(
        cart: CartState<T, Box<CartInit<T>>>,
        config: CartConfig,
        report: Rc<Cell<CartReport>>,
    ) -> Result<(), EventLoopError> {
        let event_loop = EventLoop::new()?;
        let proxy = event_loop.create_proxy();
        let display = Box::new(event_loop.owned_display_handle());
        event_loop.run_app(Self {
            failed: false,

            cart: CartEngine::new(cart, config.min_dt, config.max_dt),
            report,

            proxy,

            mailbox: WgpuMailbox::new(),
            wgpu: WgpuCtx::new(display, config.presentation),
            window_settings: config.window,
            window: None,

            frame_timing: FrameTiming::default(),
            perf_mon: PerfMon::new(config.period_frame_time_avg),
            last_present: None,

            #[cfg(feature = "diagnostics")]
            startup_diagnostics: config.diagnostics,
        })
    }
}

impl<T: Cart + 'static> ApplicationHandler for Runtime<T> {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.exit_if_failed(event_loop) {
            return;
        }

        if self.window.is_none() {
            self.initialize_window(event_loop);
        }

        if let Some(window) = self.window.clone() {
            let size = window.surface_size();
            self.create_surface(Arc::clone(&window).into(), size.width, size.height);
            window.request_redraw();
        }

        self.exit_if_failed(event_loop);
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.wgpu.surface_destroyed();
        self.exit_if_failed(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.drain_wgpu();

        if !self.failed && self.cart.is_tick_due() {
            self.on_tick(event_loop);
        }

        if self.exit_if_failed(event_loop) {
            return;
        }
        if let Some(deadline) = self.cart.run_deadline() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline.to_instant()));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.drain_wgpu();

        if !self.failed && self.wgpu.has_gpu() && self.cart.is_awaiting_init() {
            self.initialize_cart(event_loop);
            if !self.failed
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
        }

        self.exit_if_failed(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        self.drain_wgpu();

        if !self.failed {
            self.on_window_event(event_loop, event);
        }

        self.exit_if_failed(event_loop);
    }
}

impl<T: Cart + 'static> Runtime<T> {
    /// Delivers everything wgpu has sent from outside the event loop: the
    /// GPU request's result first, then any uncaptured errors and device
    /// loss.
    ///
    /// Every handler that runs cart code calls this first, so the cart never
    /// runs on a GPU that has already reported a failure.
    fn drain_wgpu(&mut self) {
        self.handle_wgpu_receive();
        self.handle_wgpu_mailbox();
    }

    /// Exits the event loop if anything has failed, and returns whether it
    /// did.
    ///
    /// Every handler calls this last. A handler with work left after the
    /// check, such as choosing the next control flow, returns early when this
    /// returns `true`.
    fn exit_if_failed(&self, event_loop: &dyn ActiveEventLoop) -> bool {
        if self.failed {
            event_loop.exit();
        }
        self.failed
    }
}

impl<T: Cart + 'static> Runtime<T> {
    /// Handles a window event once the mailboxes have been drained and
    /// nothing has failed.
    fn on_window_event(&mut self, event_loop: &dyn ActiveEventLoop, event: winit::event::WindowEvent) {
        match event {
            WindowEvent::SurfaceResized(size) => {
                let Some(window) = &self.window else { return };
                if let Err(e) = self.wgpu.resized(size.width, size.height) {
                    self.report_fatal_err(&e);
                    return;
                }
                window.request_redraw();
            }
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                self.on_redraw(event_loop);
            }

            _ => {} // Unhandled
        }
    }
}

// // Cart Lifecycle // //

impl<T: Cart + 'static> Runtime<T> {
    /// Creates the framebuffer and runs the cart's init.
    ///
    /// Calling this when the cart isn't waiting to be created is fatal, and
    /// so is an error from init.
    fn initialize_cart(&mut self, event_loop: &dyn ActiveEventLoop) {
        let Some(gpu) = self.wgpu.gpu() else {
            return;
        };
        match self.cart.init(gpu, &self.perf_mon, &self.frame_timing) {
            Ok(requests) => self.handle_requests(event_loop, requests),
            Err(err) => self.report_fatal_err(&err),
        }
    }

    /// Applies the requests the cart made during one callback.
    #[cfg_attr(
        not(feature = "diagnostics"),
        expect(clippy::unused_self, reason = "only the diagnostics feature's requests need the runtime")
    )]
    fn handle_requests(&mut self, event_loop: &dyn ActiveEventLoop, requests: Requests) {
        if requests.exit {
            event_loop.exit();
        }

        #[cfg(feature = "diagnostics")]
        self.handle_diagnostics(event_loop, requests);
    }
}
