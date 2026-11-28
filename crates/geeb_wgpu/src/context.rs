#[cfg(feature = "diagnostics")]
use std::collections::VecDeque;
use std::{num::NonZeroU32, sync::Arc};

use crate::{PresentSettings, frame::{Acquire, AcquireError, Frame, SkipReason}, gpu::{GpuError, GpuState, create_instance, request_gpu}, surface::{Presentation, SurfaceConfigurationError, UnconfiguredSurface}};

#[cfg(feature = "diagnostics")]
pub(crate) mod diagnostics;

/// The GPU and surface state for one window, driven by the runtime's events.
///
/// The GPU and the surface have independent lifetimes. A surface can exist
/// before the GPU does (while the GPU request is pending), and the GPU
/// outlives every surface. On Android, surfaces are destroyed and recreated
/// across suspend and resume while the device and its resources stay alive.
/// Each method corresponds to one runtime event, and the surface is
/// configured whenever the GPU is ready, a surface exists and the size is
/// non-zero, whichever of those happens last:
///
/// | Runtime event                    | Method                                         |
/// |----------------------------------|------------------------------------------------|
/// | A surface can be created         | [`surface_available`](Self::surface_available) |
/// | The GPU request finished         | [`gpu_arrived`](Self::gpu_arrived)             |
/// | The window was resized           | [`resized`](Self::resized)                     |
/// | The surface must be destroyed    | [`surface_destroyed`](Self::surface_destroyed) |
/// | The device was lost              | [`device_lost`](Self::device_lost)             |
/// | A frame is about to be presented | [`acquire`](Self::acquire)                     |
#[derive(Debug)]
pub struct WgpuCtx {
    /// The surface size as last reported by the runtime, or `None` if it's
    /// unknown or zero in either dimension.
    size: Option<(NonZeroU32, NonZeroU32)>,

    /// The cart's presentation settings, used whenever a surface is configured.
    settings: PresentSettings,

    /// Whether the last acquire that reached the surface found it lost.
    /// This lives here rather than on the surface because it has to survive
    /// the surface being recreated.
    was_lost: bool,

    /// The pending surface resize
    surface_needs_reconfigure: bool,

    /// The window's surface, if one exists.
    surface: SurfaceSlot,

    // !! Do not reorder the following fields !! //

    // Fields drop in declaration order, so these three must stay in this order.
    // The surface goes before the device, because surface teardown after a
    // device loss can panic otherwise (wgpu #9277). Both go before the
    // instance, because Vulkan requires the instance to outlive its surfaces
    // and devices.

    /// The GPU's lifecycle.
    gpu: GpuSlot,

    /// The instance every surface and GPU request is created from.
    instance: wgpu::Instance,

    /// Simulated results for the next acquires that reach the surface, used
    /// in order.
    #[cfg(feature = "diagnostics")]
    simulated: VecDeque<diagnostics::SimulatedAcquire>,
}

impl WgpuCtx {

    /// Creates the context with no surface and no GPU.
    ///
    /// `display` is the event loop's display handle, which the instance is
    /// created with. Nothing is requested until the first surface is available.
    #[must_use]
    pub fn new(
        display: Box<dyn wgpu::wgt::WgpuHasDisplayHandle>,
        settings: PresentSettings,
    ) -> Self {
        let instance = create_instance(display);
        Self {
            instance,
            gpu: GpuSlot::Unrequested,
            surface_needs_reconfigure: false,
            surface: SurfaceSlot::None,
            size: None,
            settings,
            was_lost: false,
            
            #[cfg(feature = "diagnostics")]
            simulated: VecDeque::new(),
        }
    }

}

impl WgpuCtx {

    /// Acquires the surface texture to present this frame.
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
    /// again after being recreated, and [`AcquireError::DeviceLost`] if the
    /// device was lost.
    pub fn acquire(&mut self) -> Result<Acquire<'_>, AcquireError> {

        // Reconfigure the surface for the pending resize
        self.prepare_surface();

        // Get and check correct basic state, known size, received gpu,
        // and a configured surface.
        if self.size.is_none() { return Ok(Acquire::Skip(SkipReason::NotReady)); }
        let Some(gpu) = self.gpu.try_acquire()? else { return Ok(Acquire::Skip(SkipReason::NotReady)); };
        let SurfaceSlot::Configured(p) = &mut self.surface else { return Ok(Acquire::Skip(SkipReason::NotReady)); }; 

        // Get current surface texture     
        p.handle_suboptimal(gpu.device());

        // Classify current texture, reconfigure and retry if surface
        // is outdated before full classification.
        // A diagnostic can replace the surface's result with a simulated one.
        #[cfg(feature = "diagnostics")]
        let simulated = self.simulated.pop_front().map(diagnostics::SimulatedAcquire::into_surface_texture);
        
        #[cfg(not(feature = "diagnostics"))]
        let simulated = None;

        #[cfg_attr(
            not(feature = "diagnostics"),
            expect(clippy::unnecessary_literal_unwrap, reason = "`simulated` is always `None` without the diagnostics feature")
        )]
        let mut result = simulated.unwrap_or_else(|| p.get_current_texture());

        if matches!(result, wgpu::CurrentSurfaceTexture::Outdated) {
            log::trace!("surface outdated: reconfiguring and acquiring again");
            p.reconfigure(gpu.device());
            result = p.get_current_texture();
        }
        let result = Self::acquire_classify(result, p, gpu);

        // Handle surface being lost twice in a row by reporting it
        let is_lost = matches!(result, Acquire::SurfaceLost);
        if is_lost && self.was_lost {
            Err(AcquireError::SurfaceLostRepeatedly)
        } else {
            self.was_lost = is_lost;
            Ok(result)
        }
    }

    /// Turns one surface acquire result into an [`Acquire`].
    ///
    /// A suboptimal texture is still returned as a frame, and the presentation
    /// records it so it can be reconfigured before the next acquire. A
    /// validation error is skipped here; a real one also reaches the
    /// uncaptured-error handler, which reports it. Every result is matched by
    /// name, so a new wgpu variant fails to compile here rather than being
    /// skipped silently.
    ///
    /// `Outdated` maps to [`SkipReason::Outdated`]: the caller reconfigures and
    /// retries an outdated surface once before classifying, so an `Outdated`
    /// reaching this function is the second one in a row.
    fn acquire_classify<'a>(
        result: wgpu::CurrentSurfaceTexture, 
        presentation: &mut Presentation, 
        gpu: &'a GpuState
    ) -> Acquire<'a> {
        match result {
            wgpu::CurrentSurfaceTexture::Success(texture) => {
                Acquire::Frame(Frame::new(texture, gpu, presentation.target()))
            },
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                presentation.mark_suboptimal();
                Acquire::Frame(Frame::new(texture, gpu, presentation.target()))
            },
            // This may be device loss in disguise; see `Acquire::SurfaceLost`.
            wgpu::CurrentSurfaceTexture::Lost => {
                log::trace!("surface lost");
                Acquire::SurfaceLost
            },
            wgpu::CurrentSurfaceTexture::Validation => {
                log::trace!("surface acquire failed validation: skipping the frame");
                Acquire::Skip(SkipReason::Validation)
            },
            wgpu::CurrentSurfaceTexture::Timeout => {
                log::trace!("surface acquire timed out: skipping the frame");
                Acquire::Skip(SkipReason::Timeout)
            },
            wgpu::CurrentSurfaceTexture::Occluded => {
                log::trace!("surface occluded: skipping the frame");
                Acquire::Skip(SkipReason::Occluded)
            },
            // Outdated will map to skip inside here, handle outdated
            // in caller to implement the initial retry.
            wgpu::CurrentSurfaceTexture::Outdated => {
                log::trace!("surface still outdated after reconfiguring: skipping the frame");
                Acquire::Skip(SkipReason::Outdated)
            },
        }
    }

    fn prepare_surface(&mut self) {
        if !self.surface_needs_reconfigure {
            return;
        }

        self.surface_needs_reconfigure = false;

        if let (
            SurfaceSlot::Configured(presentation), 
            GpuSlot::Ready(gpu), 
            Some((width, height))
        ) = (&mut self.surface, &self.gpu, self.size) {
            presentation.resize(gpu, width.get(), height.get());
        }
    }

}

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
                Some(request_gpu(&self.instance, &surface))
            },
            GpuSlot::Pending | GpuSlot::Ready(_) => None,
            GpuSlot::Lost(message) => { return Err(GpuError::DeviceLost(message.clone())); }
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

}

/// The callbacks a device reports through, installed by
/// [`WgpuCtx::gpu_arrived`].
///
/// wgpu can call both from any thread, and possibly while the runtime is in
/// the middle of a wgpu call, so they should only pass the message on to the
/// runtime, for it to act on between events.
pub struct GpuMessages {
    /// Called with each uncaptured error, such as a validation error from a
    /// call made without an error scope. It's called once for every error.
    pub on_error: Arc<dyn wgpu::UncapturedErrorHandler>,

    /// Called with wgpu's message if the device is lost unexpectedly. It isn't
    /// called when the device is destroyed deliberately.
    pub on_lost:  Box<dyn Fn(String) + Send + 'static>
}

impl WgpuCtx {
    
    /// Returns whether a surface is configured at a non-zero size on a ready GPU.
    ///
    /// This predicts whether the next [`acquire`](Self::acquire) will produce a
    /// frame. The surface can still report a timeout, an occluded window or a
    /// lost surface at acquire time, so `true` isn't a guarantee.
    #[must_use]
    pub const fn can_present(&self) -> bool {
        self.size.is_some()
            && matches!(self.gpu, GpuSlot::Ready(_))
            && matches!(self.surface, SurfaceSlot::Configured(_))
    }

    /// Returns the GPU if it's ready.
    ///
    /// Returns `None` before the GPU has been requested, while the request is
    /// pending, and after the device was lost.
    #[must_use]
    pub const fn gpu(&self) -> Option<&GpuState> {
        match &self.gpu {
            GpuSlot::Unrequested => None,
            GpuSlot::Pending => None,
            GpuSlot::Ready(gpu_state) => Some(gpu_state),
            GpuSlot::Lost(_) => None,
        }
    }

    /// Returns whether the GPU is ready, so [`gpu`](Self::gpu) returns `Some`.
    #[must_use]
    pub const fn has_gpu(&self) -> bool {
        matches!(self.gpu, GpuSlot::Ready(_))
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
    pub fn gpu_arrived(
        &mut self, 
        gpu: GpuState,
        messages: GpuMessages,
    ) -> Result<(), SurfaceConfigurationError> {
        let info = gpu.adapter().get_info();
        log::trace!("GPU ready: {} ({:?}, driver {})", info.name, info.backend, info.driver_info);

        let GpuMessages{on_error, on_lost} = messages;
        gpu.device().on_uncaptured_error(on_error);
        gpu.device().set_device_lost_callback(move |reason, message| {
            match reason {
                wgpu::DeviceLostReason::Unknown => on_lost(message),
                wgpu::DeviceLostReason::Destroyed => {
                    // Ignore, normal shutdown / reacquire
                },
            }
        });
        self.gpu = GpuSlot::Ready(gpu);
        self.try_configure()?;
        Ok(())
    }

    /// Records that the device was lost, and drops the surface and the GPU.
    ///
    /// `message` is the message passed to [`GpuMessages::on_lost`]. The surface is dropped
    /// before the device, because surface teardown after a device loss can
    /// panic otherwise (wgpu#9277). After this, the GPU stays lost:
    /// [`acquire`](Self::acquire) returns [`AcquireError::DeviceLost`], and
    /// [`surface_available`](Self::surface_available) returns
    /// [`GpuError::DeviceLost`].
    pub fn device_lost(&mut self, message: String) {
        // Surface must be destroyed before the device
        self.surface = SurfaceSlot::None;
        self.gpu = GpuSlot::Lost(message);
    }

}

impl WgpuCtx {
    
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
            SurfaceSlot::None => {},
            SurfaceSlot::Unconfigured(_) => self.try_configure()?,
            SurfaceSlot::Configured(_) => {
                self.surface_needs_reconfigure = true;
            },
        }
        Ok(())
    }

}

impl WgpuCtx {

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
        let GpuSlot::Ready(gpu) = &self.gpu else { return Ok(()) };
        let Some((width, height)) = self.size else { return Ok(()) };
        self.surface = match std::mem::take(&mut self.surface) {
            SurfaceSlot::Unconfigured(surface) => {
                self.surface_needs_reconfigure = false;
                SurfaceSlot::Configured(surface.configure(gpu, width, height, &self.settings)?)
            },
            other => other,
        };
        Ok(())
    }

}

/// The GPU's lifecycle, which is independent of any surface.
#[derive(Debug)]
pub(crate) enum GpuSlot {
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

    /// Returns the GPU for acquiring a frame, if it's ready.
    ///
    /// Returns `Ok(None)` while the GPU hasn't been requested or the request is
    /// still pending.
    ///
    /// # Errors
    ///
    /// Returns [`AcquireError::DeviceLost`], carrying wgpu's message, if the
    /// device was lost.
    fn try_acquire(&self) -> Result<Option<&GpuState>, AcquireError> {
        match self {
            GpuSlot::Unrequested => Ok(None),
            GpuSlot::Pending => Ok(None),
            GpuSlot::Ready(gpu_state) => Ok(Some(gpu_state)),
            GpuSlot::Lost(message) => Err(AcquireError::DeviceLost(message.clone())),
        }
    }

}

/// The window's surface, if one exists.
#[derive(Debug, Default)]
pub(crate) enum SurfaceSlot {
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
