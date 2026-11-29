//! The two halves of [`WgpuCtx`](crate::WgpuCtx)'s state: the GPU's
//! lifecycle and the surface's, which are independent of each other.

use crate::{AcquireError, gpu::GpuState};

use super::surface::{Presentation, UnconfiguredSurface};

/// The GPU's lifecycle, which is independent of any surface.
#[derive(Debug)]
pub(super) enum GpuSlot {
    /// No surface has been available yet, so the GPU hasn't been requested.
    Unrequested,

    /// The GPU has been requested, and the runtime is driving the request.
    Pending,

    /// The adapter, device and queue exist.
    Ready(GpuState),

    /// The device was lost. This is terminal: nothing more can use the GPU.
    /// The string is the message wgpu reported with the loss.
    Lost(String),
}

impl GpuSlot {

    /// Returns the GPU if it's ready, and `None` in every other state.
    ///
    /// Every readiness check on the slot goes through this.
    pub(super) const fn ready(&self) -> Option<&GpuState> {
        match self {
            GpuSlot::Ready(gpu_state) => Some(gpu_state),
            GpuSlot::Unrequested | GpuSlot::Pending | GpuSlot::Lost(_) => None,
        }
    }

    /// Returns the GPU if it's ready, like [`ready`](Self::ready), but treats
    /// a lost device as an error rather than as not ready.
    ///
    /// Returns `Ok(None)` while the GPU hasn't been requested or the request is
    /// still pending.
    ///
    /// # Errors
    ///
    /// Returns [`AcquireError::DeviceLost`], carrying wgpu's message, if the
    /// device was lost.
    pub(super) fn ready_or_lost(&self) -> Result<Option<&GpuState>, AcquireError> {
        if let GpuSlot::Lost(message) = self {
            return Err(AcquireError::DeviceLost(message.clone()));
        }
        Ok(self.ready())
    }

}

/// The window's surface, if one exists.
#[derive(Debug, Default)]
pub(super) enum SurfaceSlot {
    /// There's no surface, either before the first one is available or
    /// after it was destroyed.
    #[default]
    None,

    /// The surface exists but can't present yet, because the GPU isn't
    /// ready or the size is zero.
    Unconfigured(UnconfiguredSurface),

    /// The surface is configured and can acquire textures.
    Configured(Presentation),
}
