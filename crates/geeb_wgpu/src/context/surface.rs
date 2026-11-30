//! Creating, configuring and reconfiguring the window's surface.
//!
//! This module holds the surface objects, [`UnconfiguredSurface`] and
//! [`Presentation`] for a configured one, and owns every transition of a
//! configured surface: acquiring and classifying its results, the outdated
//! retry, the suboptimal state and resizes. What they're configured with is
//! decided in `config`, which is pure.

use std::num::NonZeroU32;

use crate::{Acquire, Frame, PresentSettings, SkipReason, SurfaceConfigurationError, gpu::GpuState, present::PresentTarget};

mod config;

#[cfg(test)]
mod tests;

use config::create_surface_configuration;

/// How the current surface configuration is responding to
/// [`wgpu::CurrentSurfaceTexture::Suboptimal`].
///
/// A suboptimal surface is reconfigured at most once per configuration.
/// Some platforms report `Suboptimal` on every frame no matter what: Android
/// in landscape does, because wgpu doesn't pre-rotate the swapchain.
/// Reconfiguring on every one of those frames would be wasted work, so after
/// one attempt the surface is presented as it is until the next resize or
/// reconfigure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SuboptimalState {
    /// No suboptimal frame has been seen since the last configuration.
    Fine,
    /// A suboptimal frame was seen. The surface is reconfigured before the
    /// next acquire, once the suboptimal texture has been presented.
    Pending,
    /// The surface was reconfigured after a suboptimal frame, and further
    /// suboptimal frames are presented without reconfiguring.
    Tolerated,
}

/// A configured surface that can acquire textures, together with its
/// configuration.
///
/// The configuration is kept so the surface can be reapplied after an
/// outdated swapchain or a suboptimal frame without choosing anything again,
/// and so a resize can tell whether its rebuilt configuration differs.
#[derive(Debug)]
pub(super) struct Presentation {
    /// The surface being presented to.
    surface: wgpu::Surface<'static>,
    /// The configuration most recently applied to `surface`.
    config:  wgpu::SurfaceConfiguration,
    /// How this configuration is responding to suboptimal frames.
    suboptimal: SuboptimalState,
    /// How the present writes to this surface's textures, chosen along with
    /// the configuration's format.
    present_target: PresentTarget,
}

impl Presentation {

    /// Acquires the next texture from the surface.
    ///
    /// This returns wgpu's result unchanged. [`acquire`](Self::acquire)
    /// interprets it, including the reconfigure and retry.
    fn get_current_texture(&self) -> wgpu::CurrentSurfaceTexture {
        self.surface.get_current_texture()
    }

    /// Returns how the present writes to this surface's textures. Each
    /// [`Frame`](crate::Frame) acquired from it carries this.
    const fn target(&self) -> PresentTarget {
        self.present_target
    }

}

impl Presentation {

    /// Acquires a texture and turns the surface's result into an [`Acquire`].
    ///
    /// A reconfigure scheduled by a suboptimal frame runs first. `simulated`,
    /// if given, replaces the surface's own result, and goes through the same
    /// handling. An outdated surface is reconfigured and acquired again once;
    /// the retry always asks the real surface.
    ///
    /// Losing the surface twice in a row is `WgpuCtx::acquire`'s to track,
    /// because that has to survive the surface being recreated.
    pub(super) fn acquire<'a>(
        &mut self,
        gpu: &'a GpuState,
        simulated: Option<wgpu::CurrentSurfaceTexture>,
    ) -> Acquire<'a> {
        self.handle_suboptimal(gpu.device());

        let mut result = simulated.unwrap_or_else(|| self.get_current_texture());

        if matches!(result, wgpu::CurrentSurfaceTexture::Outdated) {
            log::trace!("surface outdated: reconfiguring and acquiring again");
            self.reconfigure(gpu.device());
            result = self.get_current_texture();
        }

        self.acquire_classify(result, gpu)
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
    /// `Outdated` maps to [`SkipReason::Outdated`]: [`acquire`](Self::acquire)
    /// reconfigures and retries an outdated surface once before classifying,
    /// so an `Outdated` reaching this function is the second one in a row.
    fn acquire_classify<'a>(
        &mut self,
        result: wgpu::CurrentSurfaceTexture,
        gpu: &'a GpuState
    ) -> Acquire<'a> {
        match result {
            wgpu::CurrentSurfaceTexture::Success(texture) => {
                Acquire::Frame(Frame::new(texture, gpu, self.target()))
            },
            wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                self.mark_suboptimal();
                Acquire::Frame(Frame::new(texture, gpu, self.target()))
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
            // The first `Outdated` was already retried in `acquire`.
            wgpu::CurrentSurfaceTexture::Outdated => {
                log::trace!("surface still outdated after reconfiguring: skipping the frame");
                Acquire::Skip(SkipReason::Outdated)
            },
        }
    }

    /// Changes the surface's size and reconfigures it.
    ///
    /// The configuration is rebuilt from scratch: the surface's formats are
    /// queried again, so the format and [`PresentTarget`] can change, and the
    /// size is clamped as in [`UnconfiguredSurface::configure`].
    ///
    /// Does nothing if the rebuilt configuration matches the current one, so
    /// repeated resize events, a size that changes and changes back before
    /// the next acquire, and resizes past the clamp, cost no reconfigure.
    /// Otherwise this resets the suboptimal state, so a surface that was
    /// tolerating suboptimal frames gets one more reconfigure attempt at the
    /// new size.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
    /// no longer offers any 8-bit RGBA or BGRA format. It offered one when it
    /// was first configured, so this means the platform changed what the
    /// surface supports mid-session. The error comes back before anything is
    /// changed, so the presentation keeps its old configuration.
    pub(super) fn resize(
        &mut self,
        gpu: &GpuState,
        width: u32,
        height: u32,
        settings: &PresentSettings,
    ) -> Result<(), SurfaceConfigurationError> {
        let (config_new, present_target) = create_surface_configuration(
            &self.surface.get_capabilities(gpu.adapter()).formats,
            gpu.device().limits().max_texture_dimension_2d,
            width,
            height,
            settings,
        )?;
        if self.config == config_new {
            log::trace!("surface resize to {width}x{height} skipped: configuration unchanged");
        } else {
            log::trace!(
                "surface reconfigured for resize: {}x{} to {}x{}, {present_target:?}",
                self.config.width,
                self.config.height,
                config_new.width,
                config_new.height,
            );
            self.config = config_new;
            self.present_target = present_target;
            self.reconfigure(gpu.device());
        }
        Ok(())
    }

    /// Reapplies the current configuration to the surface.
    ///
    /// Used after an outdated or suboptimal frame, when nothing has changed,
    /// and by [`resize`](Self::resize) once it has stored the new
    /// configuration. This resets the suboptimal state to
    /// [`SuboptimalState::Fine`].
    ///
    /// No surface texture may be alive while this is called.
    fn reconfigure(&mut self, device: &wgpu::Device) {
        self.suboptimal = SuboptimalState::Fine;
        self.surface.configure(device, &self.config);
    }

}

impl Presentation {

    /// Records that the surface returned a suboptimal frame.
    ///
    /// If no suboptimal frame has been seen since the last configuration, a
    /// reconfigure is scheduled for the next acquire. Otherwise, nothing changes.
    const fn mark_suboptimal(&mut self) {
        if matches!(self.suboptimal, SuboptimalState::Fine) {
            self.suboptimal = SuboptimalState::Pending;
        }
    }

    /// Runs a scheduled suboptimal reconfigure, if one is pending.
    ///
    /// Call this before acquiring, so the suboptimal texture from the previous
    /// frame has been presented by then. After reconfiguring, further suboptimal
    /// frames are tolerated until the next resize or reconfigure.
    fn handle_suboptimal(&mut self, device: &wgpu::Device) {
        if matches!(self.suboptimal, SuboptimalState::Pending) {
            log::trace!("surface reconfigured after a suboptimal frame; further suboptimal frames are tolerated");
            self.reconfigure(device);
            self.suboptimal = SuboptimalState::Tolerated;
        }
    }

}

/// A surface that exists but hasn't been configured, so it can't present yet.
///
/// A surface stays unconfigured until there's a ready GPU and a non-zero
/// size. It's what the adapter request uses as its compatible surface, and
/// [`configure`](Self::configure) consumes it to produce a [`Presentation`],
/// so the same surface can't be used both ways.
#[derive(Debug)]
pub(super) struct UnconfiguredSurface(wgpu::Surface<'static>);

impl UnconfiguredSurface {

    /// Wraps a newly created surface that hasn't been configured.
    #[must_use]
    pub(super) const fn new(surface: wgpu::Surface<'static>) -> Self {
        Self(surface)
    }

    /// Configures the surface for presenting and returns it as a [`Presentation`].
    ///
    /// The surface uses an 8-bit RGBA or BGRA format with the sRGB colour
    /// space, chosen by [`select_format`](config::select_format) (D6): an
    /// `*Srgb` format where the surface offers one, so the hardware encodes,
    /// and otherwise a plain unorm one, so the present shader encodes.
    /// Canvases offer no sRGB formats, so web always takes the shader path.
    /// The choice is kept as the presentation's [`PresentTarget`].
    ///
    /// Presentation uses Fifo, the composite alpha mode is chosen
    /// automatically (opaque where the surface supports it), and the maximum
    /// frame latency is 2.
    ///
    /// The size is clamped to the device's `max_texture_dimension_2d`; see
    /// [`aspect_clamp_max_dim`](config::aspect_clamp_max_dim).
    ///
    /// The presentation settings aren't used yet.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
    /// offers no 8-bit RGBA or BGRA format, sRGB or plain. The surface is
    /// dropped with it.
    pub(super) fn configure(
        self,
        gpu: &GpuState,
        width: NonZeroU32,
        height: NonZeroU32,
        settings: &PresentSettings,
    ) -> Result<Presentation, SurfaceConfigurationError> {
        let limits = gpu.device().limits();
        let caps = self.0.get_capabilities(gpu.adapter());
        let (config, target) = create_surface_configuration(
            &caps.formats,
            limits.max_texture_dimension_2d,
            width.get(),
            height.get(),
            settings
        )?;
        log::trace!("surface configured: {}x{}, {target:?}", config.width, config.height);
        self.0.configure(gpu.device(), &config);
        Ok(Presentation {
            surface: self.0,
            config,
            suboptimal: SuboptimalState::Fine,
            present_target: target,
        })
    }

}
