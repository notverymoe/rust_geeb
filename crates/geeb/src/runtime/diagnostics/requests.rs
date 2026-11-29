
use winit::{application::ApplicationHandler, event_loop::ActiveEventLoop};

use crate::{Cart, cart::Requests, runtime::Runtime};

/// A runtime failure for a diagnostic cart to trigger, queued with
/// `queue_diagnostic` on any context.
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

}
