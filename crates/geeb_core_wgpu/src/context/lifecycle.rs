//! The runtime's lifecycle events: surfaces coming and going, the GPU
//! arriving or being lost, and resizes. Each one configures the surface if
//! that has just become possible.

use std::num::NonZeroU32;

use crate::{
    SurfaceConfigurationError,
    gpu::{GpuError, GpuMessages, GpuState, request_gpu},
};

use super::{
    WgpuCtx,
    slots::{GpuSlot, SurfaceSlot},
    surface::UnconfiguredSurface,
};

impl WgpuCtx {
    /// Creates a surface for the window, replacing any surface that already
    /// exists.
    ///
    /// `width` and `height` are the window's current size in physical pixels.
    /// A zero in either leaves the surface unconfigured until a non-zero size
    /// arrives through [`resized`](Self::resized). If the GPU is ready, the new
    /// surface is configured straight away.
    ///
    /// The first time this is called, it returns the GPU request future. The
    /// runtime has to drive it to completion and pass its result to
    /// [`gpu_arrived`](Self::gpu_arrived). Later calls return `None`, including
    /// while that request is still pending: the request stays valid for the new
    /// surface.
    ///
    /// # Errors
    ///
    /// Returns [`GpuError::CreateSurfaceError`] if the surface can't be created,
    /// [`GpuError::DeviceLost`] if the device has been lost, and
    /// [`GpuError::SurfaceConfigurationError`] if the GPU is ready and the
    /// surface offers no 8-bit RGBA or BGRA format, sRGB or plain.
    pub fn surface_available(
        &mut self,
        target: wgpu::SurfaceTarget<'static>,
        width: u32,
        height: u32,
    ) -> Result<Option<impl Future<Output = Result<GpuState, GpuError>> + use<>>, GpuError> {
        if !matches!(self.surface, SurfaceSlot::None) {
            log::trace!("replacing the existing surface");
        }
        self.surface = SurfaceSlot::None;
        self.size = NonZeroU32::new(width).zip(NonZeroU32::new(height));

        let surface = self.instance.create_surface(target)?;
        log::trace!("surface created at {width}x{height}");

        let request = match &self.gpu {
            GpuSlot::Unrequested => {
                log::trace!("requesting the GPU");
                self.gpu = GpuSlot::Pending;
                Some(request_gpu(&self.instance, &surface, &self.features))
            }
            GpuSlot::Pending | GpuSlot::Ready(_) => None,
            GpuSlot::Lost(message) => {
                return Err(GpuError::DeviceLost(message.clone()));
            }
        };
        self.surface = SurfaceSlot::Unconfigured(UnconfiguredSurface::new(surface));
        self.try_configure()?;
        Ok(request)
    }

    /// Drops the surface, whether or not it's configured.
    ///
    /// The GPU and every resource created on it stay alive. On Android, this
    /// has to be called before the runtime's `destroy_surfaces` handler
    /// returns, because the native window is invalid after that.
    pub fn surface_destroyed(&mut self) {
        log::trace!("surface destroyed");
        self.surface = SurfaceSlot::None;
    }

    /// Takes the GPU from a successful request, installs its callbacks, and
    /// configures any waiting surface.
    ///
    /// `messages.on_error` is installed as the device's handler for uncaptured
    /// errors, and `messages.on_lost` as its device-lost callback, filtered so
    /// it only hears about unexpected losses. See [`GpuMessages`] for what the
    /// callbacks may do.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if a surface is
    /// waiting and offers no 8-bit RGBA or BGRA format, sRGB or plain.
    pub fn gpu_arrived(&mut self, gpu: GpuState, messages: GpuMessages) -> Result<(), SurfaceConfigurationError> {
        let info = gpu.adapter().get_info();
        log::trace!(
            "GPU ready: {} ({:?}, driver {})",
            or_unknown(&info.name),
            info.backend,
            or_unknown(&info.driver_info),
        );

        gpu.install_callbacks(messages);
        self.gpu = GpuSlot::Ready(gpu);
        self.try_configure()
    }

    /// Records that the device was lost, and drops the surface and the GPU.
    ///
    /// `message` is the message passed to [`GpuMessages::on_lost`]. The
    /// surface is dropped before the device, because surface teardown after
    /// a device loss can panic otherwise (wgpu #9277). After this, the GPU
    /// stays lost:
    /// [`acquire`](Self::acquire) returns
    /// [`AcquireError::DeviceLost`](crate::AcquireError::DeviceLost), and
    /// [`surface_available`](Self::surface_available) returns
    /// [`GpuError::DeviceLost`].
    pub fn device_lost(&mut self, message: String) {
        // The surface must be dropped before the device.
        self.surface = SurfaceSlot::None;
        self.gpu = GpuSlot::Lost(message);
    }

    /// Updates the surface size.
    ///
    /// `width` and `height` are in physical pixels. A configured surface
    /// isn't reconfigured here: the new size is applied at the start of the
    /// next [`acquire`](Self::acquire), so several resizes between two frames
    /// cost one reconfigure. A zero size leaves the surface as it is, and
    /// acquiring skips until a non-zero size arrives. If the surface was
    /// waiting for a non-zero size and the GPU is ready, it's configured now,
    /// so [`can_present`](Self::can_present) is accurate straight away.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if this
    /// configures a waiting surface that offers no 8-bit RGBA or BGRA format,
    /// sRGB or plain.
    pub fn resized(&mut self, width: u32, height: u32) -> Result<(), SurfaceConfigurationError> {
        log::trace!("window resized to {width}x{height}");
        self.size = NonZeroU32::new(width).zip(NonZeroU32::new(height));
        match self.surface {
            SurfaceSlot::None => {}
            SurfaceSlot::Unconfigured(_) => self.try_configure()?,
            SurfaceSlot::Configured(_) => {
                self.surface_needs_reconfigure = true;
            }
        }
        Ok(())
    }

    /// Configures the waiting surface if the GPU is ready and the size is non-zero.
    ///
    /// Every state change that could make configuring possible calls this. If
    /// any condition isn't met yet, nothing changes and this returns `Ok`:
    /// waiting for the GPU or a size is normal, not an error. A surface
    /// that's already configured, or missing, is left alone.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
    /// offers no 8-bit RGBA or BGRA format, sRGB or plain; see
    /// [`UnconfiguredSurface::configure`].
    fn try_configure(&mut self) -> Result<(), SurfaceConfigurationError> {
        let Some(gpu) = self.gpu.ready() else { return Ok(()) };
        let Some((width, height)) = self.size else { return Ok(()) };
        self.surface = match std::mem::take(&mut self.surface) {
            SurfaceSlot::Unconfigured(surface) => {
                self.surface_needs_reconfigure = false;
                SurfaceSlot::Configured(surface.configure(gpu, width, height, &self.settings)?)
            }
            other => other,
        };
        Ok(())
    }
}

/// Returns `"unknown"` for an empty adapter info field, and the field
/// otherwise. Browsers hide the adapter's name and driver, so on web both
/// are empty.
const fn or_unknown(field: &str) -> &str {
    if field.is_empty() { "unknown" } else { field }
}
