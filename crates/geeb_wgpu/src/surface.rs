//! Creating, configuring and reconfiguring the window's surface.

use std::num::NonZeroU32;

use crate::{PresentSettings, gpu::GpuState};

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
/// The configuration is kept so the surface can be reconfigured after a
/// resize, an outdated swapchain or a suboptimal frame, without choosing the
/// format and colour space again.
#[derive(Debug)]
pub(crate) struct Presentation {
    /// The surface being presented to.
    surface: wgpu::Surface<'static>,
    /// The configuration most recently applied to `surface`.
    config:  wgpu::SurfaceConfiguration,
    /// How this configuration is responding to suboptimal frames.
    suboptimal: SuboptimalState,
}

impl Presentation {

    /// Acquires the next texture from the surface.
    ///
    /// This returns wgpu's result unchanged. Interpreting it, including
    /// reconfiguring and retrying, is up to the caller.
    pub(crate) fn get_current_texture(&self) -> wgpu::CurrentSurfaceTexture {
        self.surface.get_current_texture()
    }

}

impl Presentation {

    /// Changes the surface's size and reconfigures it.
    ///
    /// This resets the suboptimal state, so a surface that was tolerating
    /// suboptimal frames gets one more reconfigure attempt at the new size.
    pub(crate) fn resize(&mut self, device: &wgpu::Device, width: NonZeroU32, height: NonZeroU32) {
        self.config.width  = width.get();
        self.config.height = height.get();
        self.reconfigure(device);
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
    /// The surface uses a plain 8-bit format, `Bgra8Unorm` or `Rgba8Unorm`,
    /// whichever it supports, with the sRGB colour space. Encoding for the
    /// display is the present shader's job, so the same format works on every
    /// platform, including web, where canvases don't offer sRGB formats.
    /// Presentation uses Fifo, the composite alpha mode is chosen automatically
    /// (opaque where the surface supports it), and the maximum frame latency
    /// is 2.
    ///
    /// The presentation settings aren't used yet.
    ///
    /// # Panics
    ///
    /// Panics if the surface supports neither `Bgra8Unorm` nor `Rgba8Unorm`.
    /// WebGPU guarantees both, and practically every Vulkan surface supports at
    /// least one.
    #[must_use]
    pub(crate) fn configure(
        self,
        gpu: &GpuState,
        width: NonZeroU32,
        height: NonZeroU32,
        _settings: &PresentSettings,
    ) -> Presentation {
        let caps = self.0.get_capabilities(gpu.adapter());

        let format = caps.formats.iter().copied()
            .find(|format| matches!(
                format, 
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            ))
            .expect("the surface does not support Bgra8Unorm nor Rgba8Unorm");

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.get(),
            height: height.get(),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
            color_space: wgpu::SurfaceColorSpace::Srgb,
        };
        
        self.0.configure(gpu.device(), &config);
        Presentation { surface: self.0, config, suboptimal: SuboptimalState::Fine }
    }

}