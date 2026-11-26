//! Diagnostics: requests that make the runtime go through its failure and
//! recovery paths on purpose, so a diagnostic cart can test them.

use geeb_wgpu::{GpuError, GpuState};
use winit::{application::ApplicationHandler, event_loop::ActiveEventLoop};

use crate::{Cart, cart::Requests, runtime::Runtime, time::Duration};

/// A runtime failure for a diagnostic cart to trigger, queued with
/// `queue_diagnostic` on any context.
#[cfg(feature = "diagnostics")]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Diagnostic {
    /// Destroys the surface, as winit's `destroy_surfaces` does on Android
    /// suspend. The cart keeps ticking from the fallback tick.
    DestroySurface,

    /// Creates the surface, as winit's `can_create_surfaces` does on resume,
    /// replacing any surface that already exists.
    CreateSurface,

    /// Destroys the device and reports it as lost, which is fatal.
    ///
    /// wgpu reports a deliberately destroyed device with the `Destroyed`
    /// reason, which GEEB ignores, so the loss message is delivered by hand.
    LoseDevice,

    /// Makes the next acquire that reaches the surface report this result
    /// instead of acquiring a texture.
    SurfaceResult(geeb_wgpu::SimulatedAcquire)
}

impl<T: Cart + 'static> Runtime<T> {

    /// Applies the diagnostics the cart queued, in order.
    pub(crate) fn handle_diagnostics(
        &mut self, 
        event_loop: &dyn ActiveEventLoop,
        requests: Requests
    ) {
        for diagnostic in requests.diagnostics {
            match diagnostic {
                Diagnostic::DestroySurface => self.destroy_surfaces(event_loop),
                Diagnostic::CreateSurface  => self.can_create_surfaces(event_loop),
                Diagnostic::LoseDevice     => {
                    if let Some(gpu) = self.wgpu.gpu() {
                        gpu.device().destroy();
                    }
                    self.mailbox.simulate_device_lost("cart requested device loss diagnostic");
                },
                Diagnostic::SurfaceResult(result) => self.wgpu.simulate_acquire(result),
            }
        }
    }
    
    /// Applies the startup diagnostics' [`PendingSurface`] scenario, right
    /// after the GPU request has started.
    pub(crate) fn apply_pending_surface(&mut self) {
        match self.startup_diagnostics.pending_surface {
            PendingSurface::Keep => {}
            PendingSurface::Destroy => self.wgpu.surface_destroyed(),
            PendingSurface::Cycle => {
                self.wgpu.surface_destroyed();
                let Some(window) = self.window.clone() else { return };
                let size = window.surface_size();
                // The request is already pending, so this never returns a new one.
                if let Err(err) = self.wgpu.surface_available(window.into(), size.width, size.height) {
                    self.report_fatal_err(&err);
                }
            }
        }
    }

}

/// Wraps the GPU request so its result is delayed as the startup diagnostics
/// ask.
///
/// This is a free function rather than a method so the returned future
/// captures only `F`, not a borrow of the runtime.
pub(crate) fn handle_startup<F>(
    startup_diagnostics: &StartupDiagnostics, 
    gpu_req: F,
) -> impl Future<Output = Result<GpuState, GpuError>> + use<F>
where
    F: Future<Output = Result<GpuState, GpuError>>,
{
    let delay = startup_diagnostics.gpu_request_delay;
    async move {
        if let Some(delay) = delay {
            sleep(delay).await;
        }
        gpu_req.await
    }
}

/// Waits for `duration`.
///
/// On native, this blocks the thread. That's the GPU request's own worker
/// thread, so the event loop keeps running. It must never be awaited on the
/// event loop's thread.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
#[expect(clippy::unused_async, reason = "async to match the web version, which awaits a timer")]
pub(crate) async fn sleep(duration: Duration) {
    std::thread::sleep(duration);
}

/// Waits for `duration`, using the page's `setTimeout`.
///
/// Durations too long for `setTimeout` are capped at `i32::MAX`
/// milliseconds. If there's no window, this finishes immediately.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) async fn sleep(duration: Duration) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let millis = i32::try_from(duration.as_millis()).unwrap_or(i32::MAX);
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, millis);
        } else {
            let _ = resolve.call0(&wasm_bindgen::JsValue::UNDEFINED);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Startup scenarios for testing, set in `prepare`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct StartupDiagnostics {
    /// Delays the GPU request's result, so the request stays pending this long.
    pub gpu_request_delay: Option<Duration>,

    /// What happens to the surface while the request is pending.
    pub pending_surface: PendingSurface,
}

/// What happens to the surface while the GPU request is pending.
///
/// The scenario is applied right after the request starts, so pair it with
/// [`StartupDiagnostics::gpu_request_delay`] to keep the request pending
/// long enough to matter.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PendingSurface {
    /// Leave the surface alone.
    #[default]
    Keep,

    /// Destroy the surface and create it again straight away. Tests that the
    /// request stays valid for the new surface.
    Cycle,

    /// Destroy the surface and leave it destroyed. Tests that init still runs
    /// with no surface. The cart then queues `CreateSurface`.
    Destroy,
}
