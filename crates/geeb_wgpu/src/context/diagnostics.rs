//! Simulated surface results, for testing how the runtime recovers.

use std::collections::VecDeque;

use super::WgpuCtx;

/// A surface result to report on the next acquire, in place of the real one.
///
/// Each variant maps to the [`wgpu::CurrentSurfaceTexture`] variant of the
/// same name. The simulated result goes through the same handling as a real
/// one, so `Outdated` is followed by a real reconfigure and retry, and `Lost`
/// counts towards [`AcquireError::SurfaceLostRepeatedly`](crate::AcquireError::SurfaceLostRepeatedly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SimulatedAcquire {
    /// The surface was lost and has to be recreated.
    Lost,

    /// The surface no longer matches the window and has to be reconfigured.
    Outdated,

    /// No texture became available in time.
    Timeout,

    /// The window is hidden, so there's nothing to present to.
    Occluded,

    /// Acquiring the texture failed surface validation. The simulated result
    /// only skips the frame; a real one is fatal.
    Validation,
}

impl SimulatedAcquire {

    /// Returns the wgpu surface result this simulates.
    ///
    /// None of the simulated results carry a texture, so this never produces
    /// `Success` or `Suboptimal`.
    #[must_use]
    pub const fn into_surface_texture(self) -> wgpu::CurrentSurfaceTexture {
        match self {
            SimulatedAcquire::Lost       => wgpu::CurrentSurfaceTexture::Lost,
            SimulatedAcquire::Outdated   => wgpu::CurrentSurfaceTexture::Outdated,
            SimulatedAcquire::Timeout    => wgpu::CurrentSurfaceTexture::Timeout,
            SimulatedAcquire::Occluded   => wgpu::CurrentSurfaceTexture::Occluded,
            SimulatedAcquire::Validation => wgpu::CurrentSurfaceTexture::Validation,
        }
    }

}

impl WgpuCtx {

    /// Queues `result` for an upcoming acquire that reaches the surface to
    /// report, instead of acquiring a texture.
    ///
    /// Queued results are used in the order they were queued, one per
    /// acquire, so queuing two `Lost` results makes two acquires in a row
    /// report a lost surface. A result is only used once a surface is
    /// configured on a ready GPU at a non-zero size. Until then, acquiring
    /// skips as usual and the results stay queued.
    pub fn simulate_acquire(&mut self, result: SimulatedAcquire) {
        self.simulated.0.push_back(result);
    }

}

/// The simulated results queued by [`WgpuCtx::simulate_acquire`], oldest
/// first.
#[derive(Debug)]
pub(super) struct SimulatedQueue(VecDeque<SimulatedAcquire>);

impl SimulatedQueue {

    /// Returns an empty queue.
    pub(super) const fn new() -> Self {
        Self(VecDeque::new())
    }

    /// Takes the oldest queued result, as the surface result it simulates,
    /// or `None` if nothing is queued.
    pub(super) fn take(&mut self) -> Option<wgpu::CurrentSurfaceTexture> {
        self.0.pop_front().map(SimulatedAcquire::into_surface_texture)
    }

}
