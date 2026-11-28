//! Creating, configuring and reconfiguring the window's surface.

use std::num::NonZeroU32;

use wgpu::TextureFormat;

use crate::{PresentSettings, gpu::GpuState, present::{PresentEncoding, PresentTarget}};

#[cfg(test)]
mod tests;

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
pub(crate) struct Presentation {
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
    /// This returns wgpu's result unchanged. Interpreting it, including
    /// reconfiguring and retrying, is up to the caller.
    pub(crate) fn get_current_texture(&self) -> wgpu::CurrentSurfaceTexture {
        self.surface.get_current_texture()
    }

    /// Returns how the present writes to this surface's textures. Each
    /// [`Frame`](crate::Frame) acquired from it carries this.
    pub(crate) const fn target(&self) -> PresentTarget {
        self.present_target
    }

}

impl Presentation {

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
    /// # Panics
    ///
    /// Panics if the surface no longer offers any 8-bit RGBA or BGRA format.
    /// It offered one when it was first configured, so this means the
    /// platform changed what the surface supports mid-session.
    pub(crate) fn resize(&mut self, gpu: &GpuState, width: u32, height: u32) {
        let (config_new, present_target) = create_surface_configuration(
            &self.surface.get_capabilities(gpu.adapter()).formats,
            gpu.device().limits().max_texture_dimension_2d,
            width,
            height
        ).expect("previously found valid surface format, expected to continue to do so");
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
    }

    /// Reapplies the current configuration to the surface.
    ///
    /// Used after an outdated or suboptimal frame, when the size hasn't changed.
    /// This resets the suboptimal state to [`SuboptimalState::Fine`].
    ///
    /// No surface texture may be alive while this is called.
    pub(crate) fn reconfigure(&mut self, device: &wgpu::Device) {
        self.suboptimal = SuboptimalState::Fine;
        self.surface.configure(device, &self.config);
    }

}

impl Presentation {

    /// Records that the surface returned a suboptimal frame.
    ///
    /// If no suboptimal frame has been seen since the last configuration, a
    /// reconfigure is scheduled for the next acquire. Otherwise, nothing changes.
    pub(crate) const fn mark_suboptimal(&mut self) {
        if matches!(self.suboptimal, SuboptimalState::Fine) {
            self.suboptimal = SuboptimalState::Pending;
        }
    }

    /// Runs a scheduled suboptimal reconfigure, if one is pending.
    ///
    /// Call this before acquiring, so the suboptimal texture from the previous
    /// frame has been presented by then. After reconfiguring, further suboptimal
    /// frames are tolerated until the next resize or reconfigure.
    pub(crate) fn handle_suboptimal(&mut self, device: &wgpu::Device) {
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
pub(crate) struct UnconfiguredSurface(wgpu::Surface<'static>);

impl UnconfiguredSurface {

    /// Wraps a newly created surface that hasn't been configured.
    #[must_use]
    pub(crate) const fn new(surface: wgpu::Surface<'static>) -> Self {
        Self(surface)
    }

    /// Configures the surface for presenting and returns it as a [`Presentation`].
    ///
    /// The surface uses an 8-bit RGBA or BGRA format with the sRGB colour
    /// space, chosen by [`select_format`] (D6): an `*Srgb` format where the
    /// surface offers one, so the hardware encodes, and otherwise a plain
    /// unorm one, so the present shader encodes. Canvases offer no sRGB
    /// formats, so web always takes the shader path. The choice is kept as
    /// the presentation's [`PresentTarget`].
    ///
    /// Presentation uses Fifo, the composite alpha mode is chosen
    /// automatically (opaque where the surface supports it), and the maximum
    /// frame latency is 2.
    ///
    /// The size is clamped to the device's `max_texture_dimension_2d`; see
    /// [`aspect_clamp_max_dim`].
    ///
    /// The presentation settings aren't used yet.
    ///
    /// # Errors
    ///
    /// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
    /// offers no 8-bit RGBA or BGRA format, sRGB or plain. The surface is
    /// dropped with it.
    pub(crate) fn configure(
        self,
        gpu: &GpuState,
        width: NonZeroU32,
        height: NonZeroU32,
        _settings: &PresentSettings,
    ) -> Result<Presentation, SurfaceConfigurationError> {
        let limits = gpu.device().limits();
        let caps = self.0.get_capabilities(gpu.adapter());
        let (config, target) = create_surface_configuration(
            &caps.formats, 
            limits.max_texture_dimension_2d,
            width.get(), 
            height.get(), 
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

/// Why GEEB couldn't build a configuration for a surface.
///
/// This covers GEEB's own choices only. If wgpu rejects a configuration GEEB
/// built, that goes to the device's uncaptured-error handler instead, which
/// is fatal.
#[derive(Debug, thiserror::Error)]
pub enum SurfaceConfigurationError {
    /// The surface offers none of `Rgba8UnormSrgb`, `Bgra8UnormSrgb`,
    /// `Rgba8Unorm` and `Bgra8Unorm`. WebGPU guarantees the two plain ones,
    /// and practically every Vulkan surface offers at least one of the four.
    #[error("the surface offers no 8-bit RGBA or BGRA format")]
    NoValidConfig,
}

fn create_surface_configuration(
    formats: &[wgpu::TextureFormat],
    dim_limit: u32,
    width: u32,
    height: u32,
) -> Result<(wgpu::SurfaceConfiguration, PresentTarget), SurfaceConfigurationError> {

    let Ok((format, encoding)) = select_format(formats) else { 
        return Err(SurfaceConfigurationError::NoValidConfig); 
    };

    let requested = (width, height);
    let (width, height) = aspect_clamp_max_dim(dim_limit as u64, width as u64, height as u64);
    if (width, height) != requested {
        log::debug!(
            "surface size {}x{} clamped to {width}x{height} by max_texture_dimension_2d {dim_limit}",
            requested.0,
            requested.1,
        );
    }
    Ok((
        wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
            color_space: wgpu::SurfaceColorSpace::Srgb,
        },
        PresentTarget{ format, encoding }
    ))

}

fn aspect_clamp_max_dim(
    dim_limit: u64,
    width: u64,
    height: u64,
) -> (u32, u32) {
    let longest = u64::max(width, height);
    if longest <= dim_limit {
        (
            width.max(1) as u32,
            height.max(1) as u32
        )
    } else {
        (
           ((width  * dim_limit)/longest.max(1)).max(1) as u32,
           ((height * dim_limit)/longest.max(1)).max(1) as u32,
        )
    }
}

/// Chooses the SDR surface format from the formats the surface offers, and
/// who encodes for it (D6).
///
/// An 8-bit `*Srgb` format beats every plain unorm one, wherever it sits in
/// the list, because the hardware then encodes. Within each of those two
/// levels, the surface's own order decides between RGBA and BGRA, so the
/// platform's preferred format wins (on web, the browser's preferred canvas
/// format is listed first). Wider formats, such as `Rgba16Float`, are never
/// chosen here.
///
/// # Errors
///
/// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
/// offers no 8-bit RGBA or BGRA format.
fn select_format(formats: &[wgpu::TextureFormat]) -> Result<(TextureFormat, PresentEncoding), SurfaceConfigurationError> {
    const SDR_DESIRED: [(&[wgpu::TextureFormat], PresentEncoding); 2] = [
        (&[wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8UnormSrgb], PresentEncoding::HardwareSrgb),
        (&[wgpu::TextureFormat::Rgba8Unorm,     wgpu::TextureFormat::Bgra8Unorm    ], PresentEncoding::SoftwareSrgb),
    ];

    for (level, encoding) in SDR_DESIRED {
        let mut selected = None;
        for t_format in level {
            if let Some((m_idx, m_format)) = formats.iter()
                .enumerate()
                .find(|(_, m_format)| t_format == *m_format) 
            {
                if let Some((s_idx, _)) = selected {
                    if m_idx < s_idx {
                        selected = Some((m_idx, m_format));
                    }
                } else {
                    selected = Some((m_idx, m_format));
                }
            }
        }
        if let Some((_, s_format)) = selected {
            return Ok((*s_format, encoding));
        }
    }

    Err(SurfaceConfigurationError::NoValidConfig)

}