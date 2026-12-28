//! The virtual framebuffer the cart renders into, and its replacement.

use crate::{FramebufferSizing, context::aspect_clamp_max_dim};

/// The size and format of a framebuffer waiting to replace the current one.
struct FramebufferParams {
    /// The width in texels.
    width: u32,

    /// The height in texels.
    height: u32,

    /// The texture format.
    format: wgpu::TextureFormat,
}

/// The virtual framebuffer: the texture the cart renders into, which the
/// present draws onto the surface.
///
/// It lives as long as the GPU, so it survives surface loss. Its texture is
/// only replaced on request: [`Presenter::reconfigure`](crate::Presenter::reconfigure)
/// records the new size and format, and the next
/// [`Presenter::prepare`](crate::Presenter::prepare) swaps them in, destroys
/// the old texture and increments the [`generation`](Self::generation).
///
/// The texture can be rendered into, sampled and copied into
/// (`RENDER_ATTACHMENT`, `TEXTURE_BINDING` and `COPY_DST`).
pub struct Framebuffer {
    /// The replacement waiting for the next `prepare`, if one was requested.
    pending: Option<FramebufferParams>,

    /// The current texture.
    texture: wgpu::Texture,

    /// The view of the whole of the current texture.
    view: wgpu::TextureView,

    /// How many times the texture has been replaced.
    generation: u64,
}

impl Framebuffer {
    /// Returns the view of the current texture, for rendering into it.
    ///
    /// Each replacement destroys the texture behind the previous view. A
    /// clone held past a replacement makes every submit that uses it fail
    /// validation, which is fatal, so take the view again each run rather
    /// than keeping it.
    #[must_use]
    pub const fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Returns the current texture, for its size and format, or for copying
    /// into it.
    ///
    /// Like the [`view`](Self::view), it's replaced along with the
    /// framebuffer, so take it again each run rather than keeping a clone.
    /// Never destroy it: the framebuffer owns it, and destroys it itself when
    /// replacing it.
    #[must_use]
    pub const fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Returns how many times the texture has been replaced: 0 for the first
    /// one, and one more after each replacement.
    ///
    /// A change between two runs means the framebuffer was replaced, so
    /// anything built from the old view, such as a bind group, has to be
    /// rebuilt.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
}

impl Framebuffer {
    /// Creates a framebuffer of the given size and format, at generation 0,
    /// with nothing pending.
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32, format: wgpu::TextureFormat) -> Self {
        let (texture, view) = create_framebuffer_resources(device, width, height, format);
        Self { pending: None, texture, view, generation: 0 }
    }

    /// Replaces the texture with the pending one, if a replacement was
    /// requested, destroying the old texture and incrementing the generation.
    ///
    /// No command encoder may hold unsubmitted work that uses the old
    /// texture: see [`Presenter::prepare`](crate::Presenter::prepare), the
    /// only caller.
    ///
    /// Returns whether the texture was replaced.
    pub(crate) fn apply(&mut self, device: &wgpu::Device) -> bool {
        if let Some(FramebufferParams { width, height, format }) = std::mem::take(&mut self.pending) {
            let (texture, view) = create_framebuffer_resources(device, width, height, format);
            self.generation += 1;
            log::trace!("framebuffer replaced: {width}x{height} {format:?}, generation {}", self.generation);
            self.view = view;
            std::mem::replace(&mut self.texture, texture).destroy();
            true
        } else {
            false
        }
    }

    /// Returns the size the framebuffer will have after the next `apply`:
    /// the pending replacement's, or otherwise the current texture's.
    pub(crate) fn target_size(&self) -> (u32, u32) {
        self.pending.as_ref().map_or((self.texture.width(), self.texture.height()), |p| (p.width, p.height))
    }

    /// Records a replacement of the given size, without touching the current
    /// texture, overwriting any earlier pending one.
    ///
    /// A `None` format keeps the earlier pending request's format, or
    /// otherwise the current texture's.
    pub(crate) fn reconfigure(&mut self, width: u32, height: u32, format: Option<wgpu::TextureFormat>) {
        let format = format.or(self.pending.as_ref().map(|p| p.format)).unwrap_or(self.texture.format());
        self.pending = Some(FramebufferParams { width, height, format });
    }
}

/// Returns the framebuffer size `sizing` gives on a `surface` of
/// `(width, height)` physical pixels, for a device whose
/// `max_texture_dimension_2d` is `dim_limit`.
///
/// A fixed size is returned as it is. A window size is the surface's times
/// the render scale, rounded and at least 1×1, then scaled down to the limit
/// with both axes together, as the surface itself is. A render scale that
/// isn't a positive, finite number counts as 1.
pub(crate) fn size_for(sizing: FramebufferSizing, surface: (u32, u32), dim_limit: u32) -> (u32, u32) {
    match sizing {
        FramebufferSizing::Fixed { width, height } => (width.get(), height.get()),
        FramebufferSizing::Window { render_scale } => {
            let scale = if render_scale.is_finite() && render_scale > 0.0 { f64::from(render_scale) } else { 1.0 };
            // Rounded in f64, and held to `u32`, so no scale or surface can
            // overflow the clamp.
            let scaled = |pixels: u32| ((f64::from(pixels) * scale).round() as u64).clamp(1, u64::from(u32::MAX));
            aspect_clamp_max_dim(u64::from(dim_limit), scaled(surface.0), scaled(surface.1))
        }
    }
}

/// Creates a framebuffer texture of the given size and format, and a view of
/// the whole of it.
///
/// There's a single mip level, which the present's sampler relies on to
/// choose between nearest and linear filtering by scale alone.
fn create_framebuffer_resources(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Cart Framebuffer Tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("Cart Framebuffer View"),
        ..wgpu::TextureViewDescriptor::default()
    });

    (texture, view)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    /// WebGPU's default `max_texture_dimension_2d`.
    const LIMIT: u32 = 8192;

    const fn window(render_scale: f32) -> FramebufferSizing {
        FramebufferSizing::Window { render_scale }
    }

    #[test]
    fn fixed_ignores_the_surface() {
        let fixed =
            FramebufferSizing::Fixed { width: NonZeroU32::new(320).unwrap(), height: NonZeroU32::new(180).unwrap() };
        assert_eq!(size_for(fixed, (2560, 1440), LIMIT), (320, 180));
        assert_eq!(size_for(FramebufferSizing::default(), (1, 1), LIMIT), (640, 360));
    }

    #[test]
    fn window_scales_the_surface() {
        assert_eq!(size_for(window(1.0), (1920, 1080), LIMIT), (1920, 1080));
        assert_eq!(size_for(window(0.5), (1920, 1080), LIMIT), (960, 540));
        assert_eq!(size_for(window(1.5), (1280, 720), LIMIT), (1920, 1080));
    }

    /// An odd surface at half scale rounds to the nearest texel, so the
    /// aspect stays within one texel of the window's.
    #[test]
    fn window_rounds_to_whole_texels() {
        assert_eq!(size_for(window(0.5), (1281, 721), LIMIT), (641, 361));
        assert_eq!(size_for(window(0.333), (100, 100), LIMIT), (33, 33));
    }

    #[test]
    fn window_is_never_empty() {
        assert_eq!(size_for(window(0.001), (100, 50), LIMIT), (1, 1));
    }

    /// Past the limit, both axes shrink together, keeping the aspect.
    #[test]
    fn window_clamps_to_the_limit_keeping_the_aspect() {
        assert_eq!(size_for(window(2.0), (3840, 2160), LIMIT), (7680, 4320));
        assert_eq!(size_for(window(3.0), (3840, 2160), LIMIT), (8192, 4608));
    }

    /// However large the scale, the size is one the device takes.
    #[test]
    fn absurd_scales_stay_within_the_limit() {
        for scale in [1.0e7, 1.0e13, f32::MAX] {
            let (width, height) = size_for(window(scale), (1920, 1080), LIMIT);
            assert!((1..=LIMIT).contains(&width) && (1..=LIMIT).contains(&height), "{scale}: {width}×{height}");
        }
    }

    #[test]
    fn invalid_scales_count_as_one() {
        for scale in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(size_for(window(scale), (800, 600), LIMIT), (800, 600), "{scale}");
        }
    }
}
