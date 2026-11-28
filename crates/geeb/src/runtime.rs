//! The winit application that owns the window and GPU and drives the cart.
//!
//! Every handler calls `event_loop.exit()` before returning if anything has
//! failed. The handlers that run cart code drain the GPU mailboxes first, and
//! only run their body if nothing has failed. Fatal errors set `failed`
//! rather than returning early, so the exit check is never skipped.

use std::{cell::Cell, error::Error, fmt::Display, rc::Rc, sync::Arc};
use geeb_wgpu::{Acquire, SkipReason, WgpuCtx};
use winit::{application::ApplicationHandler, error::EventLoopError, event::WindowEvent, event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy}, window::Window};

mod async_mailbox;
mod wgpu_mailbox;
pub(crate) mod tick_clock;

mod cart_engine;
pub(crate) use cart_engine::CartState;

#[cfg(feature = "diagnostics")]
pub(crate) mod diagnostics;

use crate::{Cart, cart::{CartInit, CartReport, Requests}, config::{CartConfig, WindowSettings}, runtime::{cart_engine::CartEngine, wgpu_mailbox::WgpuMailbox}};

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
    wgpu:    WgpuCtx,

    /// The settings the window is created with.
    window_settings: WindowSettings,

    /// The window, created on the first `can_create_surfaces`.
    window: Option<Arc<dyn Window>>,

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
        cart:   CartState<T, Box<CartInit<T>>>,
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
            wgpu:    WgpuCtx::new(display, config.presentation),
            window_settings: config.window,
            window:  None,

            #[cfg(feature = "diagnostics")]
            startup_diagnostics: config.diagnostics
        })
    }

}

impl<T: Cart + 'static> ApplicationHandler for Runtime<T> {

    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.failed {
            event_loop.exit();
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

        if self.failed {
            event_loop.exit();
        }
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.wgpu.surface_destroyed();
        if self.failed {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.handle_wgpu_receive();
        self.handle_wgpu_mailbox();

        if !self.failed && self.cart.is_tick_due() {
            self.on_tick(event_loop);
        }

        if self.failed {
            event_loop.exit();
        } else if let Some(deadline) = self.cart.run_deadline() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.handle_wgpu_receive();
        self.handle_wgpu_mailbox();

        if !self.failed && self.wgpu.has_gpu() && self.cart.is_awaiting_init() {
            self.initialize_cart(event_loop);
            if !self.failed && let Some(window) = &self.window {
                window.request_redraw();
            }
        }

        if self.failed { 
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        self.handle_wgpu_receive();
        self.handle_wgpu_mailbox();  

        if !self.failed {
            self.on_window_event(event_loop, event);
        }

        if self.failed {
            event_loop.exit();
        }
    }

}

impl<T: Cart + 'static> Runtime<T> {

    /// Handles a window event once the mailboxes have been drained and
    /// nothing has failed.
    fn on_window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        event: winit::event::WindowEvent,
    ) {
        match event {
            WindowEvent::SurfaceResized(size) => {
                let Some(window) = &self.window else { return };
                if let Err(e) = self.wgpu.resized(size.width, size.height) {
                    self.report_fatal_err(&e);
                    return;
                }
                window.request_redraw();
            },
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

// // Wgpu Lifecycle // //

impl<T: Cart + 'static> Runtime<T> {


    /// Acquires a surface texture and, if that succeeds, runs the cart and
    /// presents.
    ///
    /// The texture is acquired before the cart runs, so the cart only runs
    /// when its drawing can be shown, and reads its state after any wait for
    /// the texture. A skipped or lost acquire runs neither `tick` nor
    /// `draw`. The next redraw is requested after a present, and after an
    /// acquire timeout, which will probably succeed if tried again. Any other
    /// skip waits for an event or the fallback tick to restart redraws. A lost
    /// surface is recreated straight away.
    fn on_redraw(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
    ) {
        // Early return if we're not/can't run
        if self.failed || !self.cart.is_running() {
            return;
        }

        let mut surface_lost = false;
        match self.wgpu.acquire() {
            Ok(Acquire::Frame(frame)) => {
                let Some(requests) = self.cart.run(frame.gpu(), Some(&frame)) else { return; };
                if let Some(window) = &self.window {
                    window.pre_present_notify();
                    frame.present();
                    window.request_redraw();
                }
                self.handle_requests(event_loop, requests);
            },
            Ok(Acquire::Skip(SkipReason::Timeout)) => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            Ok(Acquire::Skip(_)) => {}, // Skip, render nothing this time
            Ok(Acquire::SurfaceLost) => {
                surface_lost = true;
            },
            Err(err) => { 
                report_fatal_err_with(&self.report, &err);
                self.failed = true;
            },
        }

        if surface_lost {
            self.on_surface_lost();
        }
    }

    /// Runs the fallback tick: the cart's `tick` without a `draw`, for when
    /// no run has started for `max_dt`.
    ///
    /// The tick's work is submitted but never presented. A redraw is then
    /// requested if the surface can present, so the next redraw draws this
    /// tick's update.
    fn on_tick(&mut self, event_loop: &dyn ActiveEventLoop) {
        let Some(gpu) = self.wgpu.gpu() else { return; };
        let Some(requests) = self.cart.run(gpu, None) else { return };

        // Restarts the redraw loop after a transient skip. A hidden window just
        // holds the request until it's visible again.
        if self.wgpu.can_present() && let Some(window) = &self.window {
            window.request_redraw();
        }

        self.handle_requests(event_loop, requests);
    }

}

impl<T: Cart + 'static> Runtime<T> {
    /// Creates the window from the window settings. Failing to create it is
    /// fatal.
    fn initialize_window(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attrib = self.window_settings.as_window_attributes();
        self.window = Some(match event_loop.create_window(attrib) {
            Ok(window) => Arc::<dyn Window>::from(window),
            Err(err) => {
                self.report_fatal_err(&err);
                return;
            }
        });
    }

    /// Creates a surface for `display`, and starts the GPU request if this is
    /// the first surface.
    ///
    /// `width` and `height` are the window's size in physical pixels.
    fn create_surface(&mut self, display: wgpu::SurfaceTarget<'static>, width: u32, height: u32) {
        match self.wgpu.surface_available(display, width, height) {
            Ok(Some(gpu_req)) => {
                #[cfg(feature = "diagnostics")]
                let gpu_req = diagnostics::handle_startup(&self.startup_diagnostics, gpu_req);
                
                self.mailbox.wait_for_gpu(gpu_req, self.proxy.clone());

                #[cfg(feature = "diagnostics")]
                self.apply_pending_surface();
            },
            Ok(None) => {
                // Already requested / fulfilled
            },
            Err(err) => {
                self.report_fatal_err(&err);
            }
        }
    }

}

impl<T: Cart + 'static> Runtime<T> {

    /// Passes the GPU to the context if the request has finished. A failed
    /// request is fatal.
    ///
    /// Does nothing once something has failed, since GEEB is exiting.
    fn handle_wgpu_receive(&mut self) {
        if self.failed { return; }
        match self.mailbox.try_recv_gpu() {
            Ok(None) => {},
            Ok(Some((Ok(gpu), messages))) => {
                if let Err(e) = self.wgpu.gpu_arrived(gpu, messages) {
                    self.report_fatal_err(&e);
                }
            }
            Ok(Some((Err(err), _))) => {
                self.report_fatal_err(&err);
            }
            Err(err) => {
                self.report_fatal_err(&err);
            }
        }
    }

    /// Handles every waiting wgpu message. Uncaptured errors and device loss
    /// are both fatal.
    ///
    /// Does nothing once something has failed, so the errors that often
    /// follow a first failure (several at once on web) aren't logged as more
    /// fatal errors. Messages already waiting in the same drain as the first
    /// failure are still logged; only the first reaches the cart's report.
    fn handle_wgpu_mailbox(&mut self) {
        if self.failed { return; }
        while let Some(event) = self.mailbox.next_message() {
            match event {
                wgpu_mailbox::WgpuMailboxMessage::ErrorMessage(msg) => {
                    self.report_fatal_disp(&msg);
                },
                wgpu_mailbox::WgpuMailboxMessage::LostMessage(msg) => {
                    self.report_fatal_disp(&msg);
                    self.wgpu.device_lost(msg);
                }
            }
        }
    }

    /// Recreates the surface after an acquire found it lost.
    ///
    /// The mailbox is drained first, because a lost surface can be the first
    /// sign of a lost device, and recreating the surface then would only hide
    /// the real error.
    fn on_surface_lost(&mut self) {
        self.handle_wgpu_mailbox(); 
        if self.failed { return; }

        let Some(window) = self.window.clone() else { return; };

        let size = window.surface_size();
        self.create_surface(Arc::clone(&window).into(), size.width, size.height);

        window.request_redraw();
    }
}


// // Cart Lifecycle // //

impl<T: Cart + 'static> Runtime<T> {

    /// Creates the framebuffer and runs the cart's init.
    ///
    /// Calling this when the cart isn't waiting to be created is fatal, and
    /// so is an error from init.
    fn initialize_cart(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
    ) {
        let Some(gpu) = self.wgpu.gpu() else { return; };
        match self.cart.init(gpu) {
            Ok(requests) => self.handle_requests(event_loop, requests),
            Err(err) => self.report_fatal_err(&err)
        }
    }

    /// Applies the requests the cart made during one callback.
    #[cfg_attr(
        not(feature = "diagnostics"),
        expect(clippy::unused_self, reason = "only the diagnostics feature's requests need the runtime")
    )]
    fn handle_requests(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        requests: Requests
    ) {
        if requests.exit {
            event_loop.exit();
        }

        #[cfg(feature = "diagnostics")]
        self.handle_diagnostics(event_loop, requests);
    }
}

// // Error Reporting // //

impl<T: Cart + 'static> Runtime<T> {

    /// Reports a fatal error, with its sources, and marks the runtime failed.
    fn report_fatal_err(&mut self, err: &(dyn Error + 'static)) {
        report_fatal_err_with(&self.report, err);
        self.failed = true;
    }

    /// Reports a fatal message and marks the runtime failed.
    fn report_fatal_disp(&mut self, err: &(dyn Display + 'static)) {
        report_fatal_disp_with(&self.report, err);
        self.failed = true;
    }

}

/// Logs a fatal error message, and passes it to the cart's report callback
/// if it hasn't been called yet.
///
/// This takes the report rather than the runtime, so it can be used while
/// other parts of the runtime are borrowed, and before the runtime exists.
pub(crate) fn report_fatal_disp_with(
    report: &Rc<Cell<CartReport>>,
    message: &(dyn Display + 'static),
) {
    log::error!("fatal error: {message}");
    if let Some(report) = report.take() {
        report(message);
    }
}

/// Logs a fatal error and passes it to the cart's report callback, like
/// [`report_fatal_disp_with`].
///
/// The message is the error followed by each of its sources, separated by
/// `": "`.
pub(crate) fn report_fatal_err_with(
    report: &Rc<Cell<CartReport>>,
    error: &(dyn Error + 'static),
) {
    let mut message = error.to_string();
    for source in std::iter::successors(error.source(), |&e| e.source()) {
        message.push_str(": ");
        message.push_str(&source.to_string());
    }
    report_fatal_disp_with(report, &message);
}