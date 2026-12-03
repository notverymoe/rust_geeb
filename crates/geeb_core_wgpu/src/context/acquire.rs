//! Acquiring a frame: applying a pending resize, checking that the surface
//! can be reached, and tracking a surface lost twice in a row. Turning the
//! surface's result into an [`Acquire`] is `Presentation::acquire`'s job.

use crate::{Acquire, AcquireError, SkipReason, SurfaceConfigurationError};

use super::{WgpuCtx, slots::SurfaceSlot};

impl WgpuCtx {
    /// Acquires the surface texture to present this frame.
    ///
    /// A resize that arrived since the last acquire is applied first, so the
    /// texture is acquired at the window's current size.
    ///
    /// This handles every surface result itself. A suboptimal surface is
    /// presented and then reconfigured once, before the next acquire. An
    /// outdated surface is reconfigured and acquired again once. A lost surface
    /// is reported as [`Acquire::SurfaceLost`] so the runtime can recreate it.
    /// When no surface is configured, the GPU isn't ready or the size is zero,
    /// this returns [`SkipReason::NotReady`] without touching the surface.
    /// Every other skip carries the surface's reason.
    ///
    /// With the `diagnostics` feature, the oldest result queued by
    /// `simulate_acquire` replaces the surface's own result here, and is
    /// handled the same way.
    ///
    /// The returned frame borrows the context, so nothing else can change the
    /// surface until the frame is presented or dropped.
    ///
    /// # Errors
    ///
    /// Returns [`AcquireError::SurfaceLostRepeatedly`] if the surface is lost
    /// again after being recreated, [`AcquireError::DeviceLost`] if the
    /// device was lost, and [`AcquireError::SurfaceConfigurationError`] if a
    /// pending resize finds that the surface no longer offers any 8-bit RGBA
    /// or BGRA format.
    pub fn acquire(&mut self) -> Result<Acquire<'_>, AcquireError> {
        // Reconfigure the surface for the pending resize.
        self.prepare_surface()?;

        // Skip without touching the surface until there's a size, a ready GPU
        // and a configured surface. A lost device is an error instead.
        if self.size.is_none() {
            return Ok(Acquire::Skip(SkipReason::NotReady));
        }
        let Some(gpu) = self.gpu.ready_or_lost()? else {
            return Ok(Acquire::Skip(SkipReason::NotReady));
        };
        let SurfaceSlot::Configured(p) = &mut self.surface else {
            return Ok(Acquire::Skip(SkipReason::NotReady));
        };

        // Only taken once the surface is reachable, so queued results wait
        // for a configured surface rather than being used up by skips.
        let simulated = self.simulated.take();
        let result = p.acquire(gpu, simulated);

        // Lost twice in a row, with the surface recreated in between.
        let is_lost = matches!(result, Acquire::SurfaceLost);
        if is_lost && self.was_lost {
            return Err(AcquireError::SurfaceLostRepeatedly);
        }
        self.was_lost = is_lost;
        Ok(result)
    }

    /// Applies a pending resize to the configured surface, if there is one.
    ///
    /// The pending flag is cleared whether or not anything is applied. With
    /// no configured surface, no ready GPU or a zero size, there's nothing to
    /// apply now, and a later [`resized`](Self::resized) sets the flag again.
    /// The resize itself does nothing if the rebuilt configuration matches
    /// the current one. The flag is cleared before resizing, so a failure
    /// isn't retried on every frame.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
    /// no longer offers any 8-bit RGBA or BGRA format; see
    /// `Presentation::resize`.
    fn prepare_surface(&mut self) -> Result<(), SurfaceConfigurationError> {
        if !self.surface_needs_reconfigure {
            return Ok(());
        }

        self.surface_needs_reconfigure = false;

        if let (SurfaceSlot::Configured(presentation), Some(gpu), Some((width, height))) =
            (&mut self.surface, self.gpu.ready(), self.size)
        {
            presentation.resize(gpu, width.get(), height.get(), &self.settings)?;
        }
        Ok(())
    }
}
