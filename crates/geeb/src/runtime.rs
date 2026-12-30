//! The winit application that owns the window and GPU and drives the cart.
//!
//! Every handler ends with `exit_if_failed`. The handlers that run cart code
//! start with `drain_wgpu`, and only run their body if nothing has failed.
//! Fatal errors set `failed` rather than returning early, so the exit check is
//! never skipped.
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

use std::{cell::Cell, rc::Rc, sync::Arc};

use crate::jobs::{CartJobs, JobContext};
use geeb_core_files::{Files, FilesIdentity};
use winit::{
    application::ApplicationHandler,
    error::EventLoopError,
    event::{ButtonSource, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::PhysicalKey,
    window::Window,
};

use geeb_core_input::{
    InputManager, ModularMode,
    backend::{BackendEvent, MouseEvent, MouseInput},
    gilrs::{GilrsBackend, GilrsError},
};
use geeb_core_wgpu::{FramebufferSizing, WgpuCtx};

mod async_mailbox;
pub(crate) mod frame_timing;
pub(crate) mod perfmon;
pub(crate) mod tick_clock;
mod wgpu_mailbox;

mod cart_engine;
pub(crate) use cart_engine::CartState;

mod grab;
use grab::PointerGrab;

#[cfg(feature = "capture")]
mod capture;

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

#[derive(Debug)]
pub(crate) enum RequestEvent {
    Exit,
    ChangeRightStickMode(ModularMode, usize),
    SetFramebufferSizing(FramebufferSizing),

    #[cfg(feature = "capture")]
    Capture(geeb_core_wgpu::CaptureTarget, String),

    #[cfg(feature = "diagnostics")]
    Diagnostic(crate::diagnostics::Diagnostic),
}

/// The winit application that runs a cart.
pub(crate) struct Runtime<T: Cart> {
    /// Receives every raw input event: the window's from its handlers as
    /// they arrive, and the pads' when they're polled before each run.
    input_manager: InputManager,

    /// The pad backend, or `None` where gilrs has no backend (Android) or
    /// failed to start, in which case pads are simply absent.
    input_gilrs: Option<GilrsBackend>,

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

    /// The pointer grab: whether it's held, and on web, the browser's
    /// reports of it.
    grab: PointerGrab,

    /// The cart's jobs. Declared before the files, so it drops first: the
    /// native workers stop before the files they lend jobs go.
    jobs: CartJobs,

    /// The cart's files, which every callback reaches through its context,
    /// and which write captures.
    files: Files,

    /// Captures on their way back from the GPU, in the order requested.
    #[cfg(feature = "capture")]
    captures: Vec<capture::PendingCapture>,

    /// Scenarios to run while the GPU request is pending.
    #[cfg(feature = "diagnostics")]
    startup_diagnostics: diagnostics::StartupDiagnostics,

    /// The input script driving this run, if one was requested, in which
    /// case real input is ignored.
    #[cfg(feature = "diagnostics")]
    script: Option<diagnostics::InputScript>,

    /// The periodic frame-time log, if one was requested.
    #[cfg(feature = "diagnostics")]
    frame_time_log: Option<diagnostics::FrameTimeLog>,
}

impl<T: Cart + 'static> Runtime<T> {
    /// Creates the event loop and runs the cart on it until GEEB exits.
    ///
    /// Fatal errors inside the event loop are reported through `report` and
    /// end the loop, so they don't appear in the result.
    ///
    /// The cart's files are set up first, for the cart `qualifier`,
    /// `organization` and `application` name. Files that can't be set up,
    /// and an input script that can't be loaded, are reported the same way,
    /// and the event loop never starts.
    ///
    /// # Errors
    ///
    /// Returns an error if the event loop can't be created or run.
    pub(crate) fn start(
        cart: CartState<T, Box<CartInit<T>>>,
        config: CartConfig,
        report: Rc<Cell<CartReport>>,
        qualifier: &'static str,
        organization: &'static str,
        application: &'static str,
    ) -> Result<(), EventLoopError> {
        let files = match Files::new(
            &FilesIdentity {
                qualifier: qualifier.to_owned(),
                organization: organization.to_owned(),
                application: application.to_owned(),
            },
            config.files,
        ) {
            Ok(files) => files,
            Err(err) => {
                report_fatal_err_with(&report, &err);
                return Ok(());
            }
        };
        let jobs = CartJobs::new("geeb", config.jobs, JobContext::new(&files));

        #[cfg_attr(not(feature = "diagnostics"), expect(unused_mut, reason = "only a script changes the manager"))]
        let mut input_manager = InputManager::default();

        #[cfg(feature = "diagnostics")]
        let script = match diagnostics::requested_input_script() {
            Ok(script) => script,
            Err(err) => {
                report_fatal_err_with(&report, &err);
                return Ok(());
            }
        };

        #[cfg(feature = "diagnostics")]
        if script.is_some() {
            input_manager.start_script();
        }

        let event_loop = EventLoop::new()?;
        let proxy = event_loop.create_proxy();
        let display = Box::new(event_loop.owned_display_handle());

        #[cfg_attr(not(feature = "diagnostics"), expect(unused_mut, reason = "only diagnostics fix the dt"))]
        let mut cart = CartEngine::new(cart, config.timing.min_dt, config.timing.max_dt, config.graphics.framebuffer);

        #[cfg(feature = "diagnostics")]
        cart.set_fixed_dt(diagnostics::requested_fixed_dt());

        event_loop.run_app(Box::new(Self {
            input_manager,
            input_gilrs: match GilrsBackend::new() {
                Ok(input_gilrs) => Some(input_gilrs),
                Err(GilrsError::NotImplemented(_)) => None, // Ignore, android
                Err(e) => {
                    log::warn!("Failed to initialize GILRS: {e}");
                    None
                }
            },

            failed: false,

            cart,
            report,

            proxy,

            mailbox: WgpuMailbox::new(),
            wgpu: WgpuCtx::new(display, config.graphics.presentation, config.graphics.features),
            window_settings: config.window,
            window: None,

            frame_timing: FrameTiming::default(),
            perf_mon: PerfMon::new(config.timing.period_frame_time_avg),
            last_present: None,

            grab: PointerGrab::default(),

            files,
            jobs,

            #[cfg(feature = "capture")]
            captures: Vec::new(),

            #[cfg(feature = "diagnostics")]
            startup_diagnostics: config.diagnostics,
            #[cfg(feature = "diagnostics")]
            script,
            #[cfg(feature = "diagnostics")]
            frame_time_log: diagnostics::FrameTimeLog::requested(),
        }))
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

    fn device_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _device_id: Option<winit::event::DeviceId>,
        event: winit::event::DeviceEvent,
    ) {
        if !self.failed {
            self.on_device_event(event_loop, event);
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
    fn update_gilrs_input(input_manager: &mut InputManager, gilrs: Option<&mut GilrsBackend>) {
        if let Some(gilrs) = gilrs {
            while let Some(ev) = gilrs.next_event() {
                input_manager.on_event(ev);
            }
        }
    }

    /// Handles a device event: raw mouse motion, passed on whenever winit
    /// reports it, focused or not.
    fn on_device_event(&mut self, _event_loop: &dyn ActiveEventLoop, event: winit::event::DeviceEvent) {
        #[allow(clippy::single_match)]
        match event {
            winit::event::DeviceEvent::PointerMotion { delta: (dx, dy) } => {
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::MoveX, dx));
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::MoveY, dy));
            }
            _ => {}
        }
    }

    /// Handles a window event once the mailboxes have been drained and
    /// nothing has failed.
    fn on_window_event(&mut self, event_loop: &dyn ActiveEventLoop, event: winit::event::WindowEvent) {
        match event {
            // Physical keys only; unidentified keys are dropped.
            //
            // Repeats and synthetic events pass through. A press on a key the
            // mapping already holds changes nothing, so neither adds an edge
            // to a held key; for a key the mapping doesn't hold, either one
            // stands in for a press that never arrived:
            // - X11 and Windows can send a synthetic press for each key held
            //   through a refocus. It arrives before the grab can be back,
            //   so the mapping drops it, and the key reads as up until its
            //   next repeat or press.
            // - On X11, the first autorepeat after a refocus arrives without
            //   the repeat flag, so filtering repeats couldn't drop it anyway.
            // - Wayland sends nothing for a key held through a refocus, not
            //   even repeats, so the key reads as up until pressed again.
            WindowEvent::KeyboardInput {
                device_id: _,
                event_time: _,
                event: KeyEvent { physical_key: PhysicalKey::Code(key), state, .. },
                is_synthetic: _,
            } => {
                self.input_manager.on_event(BackendEvent::keyboard_input_key(key, state == ElementState::Pressed));
            }
            WindowEvent::Focused(focused) => {
                log::debug!("Window focus: {focused}");
                Self::update_gilrs_input(&mut self.input_manager, self.input_gilrs.as_mut());
                self.input_manager.on_event(BackendEvent::Focus(focused));
                // Losing focus releases the grab, so returning to the window
                // never grabs by itself (Wayland's lock would otherwise
                // reactivate when the pointer comes back).
                if !focused
                    && let Some(window) = self.window.as_deref()
                    && let Some(held) = self.grab.release(window)
                {
                    self.input_manager.on_event(BackendEvent::Mouse(MouseEvent::Grab(held)));
                }
            }
            // Mouse buttons from the primary pointer. Touch and pen input
            // aren't handled.
            WindowEvent::PointerButton {
                device_id: _,
                event_time: _,
                state,
                position: _,
                primary: true,
                button: ButtonSource::Mouse(button),
                is_macos_activation_click: _,
            } => {
                if let Some(ev) = winit_mouse_button_event(button, state) {
                    self.input_manager.on_event(ev);
                }
            }
            WindowEvent::MouseWheel { delta: MouseScrollDelta::LineDelta(lx, ly), .. } => {
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::ScrollLinesX, lx as f64));
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::ScrollLinesY, ly as f64));
            }
            WindowEvent::MouseWheel { delta: MouseScrollDelta::PixelDelta(p), .. } => {
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::ScrollPixelsX, p.x));
                self.input_manager.on_event(BackendEvent::mouse_input(MouseInput::ScrollPixelsY, p.y));
            }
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

impl<T: Cart + 'static> Runtime<T> {
    /// Polls every pending pad event and grab report into the input manager,
    /// has it process everything received since the last run, then tries for
    /// the grab if that asked for it. On web, a refused grab counts as taken
    /// while a pad is connected.
    ///
    /// `grab_force` tries for the grab regardless, as on entering fullscreen.
    /// A grab taken here is reported for the next run.
    ///
    /// Called just before each run of the cart, from a redraw or the
    /// fallback tick. It takes the fields it needs rather than `self`, so
    /// callers can hold other borrows of the runtime.
    fn update_input(
        window: Option<&dyn Window>,
        input_manager: &mut InputManager,
        mut gilrs: Option<&mut GilrsBackend>,
        grab: &mut PointerGrab,
        grab_force: bool,
    ) {
        Self::update_gilrs_input(input_manager, gilrs.as_deref_mut());
        let pad_connected = gilrs.is_some_and(|gilrs| gilrs.has_connected_pad());
        if let Some(held) = grab.poll(pad_connected) {
            input_manager.on_event(BackendEvent::Mouse(MouseEvent::Grab(held)));
        }
        let grab_requested = input_manager.process();
        let wants_grab = ((grab_requested && !grab.held()) || grab_force) && !is_scripted(input_manager);
        if wants_grab
            && let Some(window) = window
            && let Some(held) = grab.try_acquire(window)
        {
            input_manager.on_event(BackendEvent::Mouse(MouseEvent::Grab(held)));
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
        let window = self.window.as_deref();
        let is_fullscreen = window.is_some_and(|w| w.fullscreen().is_some());
        Self::update_input(window, &mut self.input_manager, self.input_gilrs.as_mut(), &mut self.grab, is_fullscreen);
        // A window-sized framebuffer starts at the window's size, and follows
        // the surface's from the first frame.
        let surface = window.map_or((1, 1), |w| {
            let size = w.surface_size();
            (size.width, size.height)
        });
        match self.cart.init(
            gpu,
            surface,
            &self.perf_mon,
            &self.frame_timing,
            &mut self.input_manager,
            &self.files,
            &mut self.jobs,
        ) {
            Ok(requests) => {
                self.handle_requests(event_loop, requests);
                self.input_manager.mark_ready();
            }
            Err(err) => self.report_fatal_err(&err),
        }
    }

    /// Applies the requests the cart made during one callback.
    fn handle_requests(&mut self, event_loop: &dyn ActiveEventLoop, requests: Requests) {
        for request in requests.into_iter() {
            match request {
                RequestEvent::Exit => event_loop.exit(),
                RequestEvent::ChangeRightStickMode(mode, player) => {
                    self.input_manager.set_stick_mode(mode, player);
                }
                RequestEvent::SetFramebufferSizing(sizing) => {
                    self.cart.set_framebuffer_sizing(sizing);
                }
                #[cfg(feature = "capture")]
                RequestEvent::Capture(target, name) => {
                    self.start_capture(target, name);
                }
                #[cfg(feature = "diagnostics")]
                RequestEvent::Diagnostic(diagnostic) => {
                    self.handle_diagnostic(event_loop, diagnostic);
                }
            }
        }
    }
}

/// Returns whether an input script drives input, in which case the real
/// pointer is never grabbed.
#[cfg(feature = "diagnostics")]
const fn is_scripted(input_manager: &InputManager) -> bool {
    input_manager.is_scripted()
}

/// Without diagnostics, there are no input scripts.
#[cfg(not(feature = "diagnostics"))]
const fn is_scripted(_input_manager: &InputManager) -> bool {
    false
}

/// Translates a winit mouse button, or returns `None` for buttons beyond the
/// five named ones.
fn winit_mouse_button_event(button: MouseButton, state: ElementState) -> Option<BackendEvent> {
    let key = match button {
        MouseButton::Left => Some(MouseInput::Left),
        MouseButton::Right => Some(MouseInput::Right),
        MouseButton::Middle => Some(MouseInput::Middle),
        MouseButton::Back => Some(MouseInput::Back),
        MouseButton::Forward => Some(MouseInput::Forward),
        _ => None,
    }?;
    Some(BackendEvent::mouse_input_key(key, state == ElementState::Pressed))
}

#[cfg(test)]
mod tests {
    use super::*;

    use geeb_core_input::backend::MouseEvent;

    /// Translates a button and unpacks it for comparison, since the raw
    /// event types don't implement `PartialEq`. Panics on any other event.
    fn translate(button: MouseButton, state: ElementState) -> Option<(MouseInput, f64)> {
        match winit_mouse_button_event(button, state)? {
            BackendEvent::Mouse(MouseEvent::Input { source, state }) => Some((source, state)),
            other => panic!("not a mouse input: {other:?}"),
        }
    }

    #[test]
    fn named_mouse_buttons_keep_their_names_and_state() {
        let buttons = [
            (MouseButton::Left, MouseInput::Left),
            (MouseButton::Right, MouseInput::Right),
            (MouseButton::Middle, MouseInput::Middle),
            (MouseButton::Back, MouseInput::Back),
            (MouseButton::Forward, MouseInput::Forward),
        ];
        for (button, input) in buttons {
            for (state, value) in [(ElementState::Pressed, 1.0), (ElementState::Released, 0.0)] {
                assert_eq!(translate(button, state), Some((input, value)), "{button:?} {state:?}");
            }
        }
    }

    #[test]
    fn extra_mouse_buttons_are_dropped() {
        assert!(winit_mouse_button_event(MouseButton::Button6, ElementState::Pressed).is_none());
    }
}
