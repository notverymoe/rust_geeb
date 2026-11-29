//! The virtual framebuffer the cart renders into, and its replacement.

/// The size and format of a framebuffer waiting to replace the current one.
struct FramebufferParams {
    /// The width in texels.
    width:  u32,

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
    pub(crate) fn new(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Self {
        let (texture, view) = create_framebuffer_resources(
            device,
            width,
            height,
            format,
        );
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
        if let Some(FramebufferParams{width, height, format}) = std::mem::take(&mut self.pending) {
            let (texture, view) = create_framebuffer_resources(
                device,
                width,
                height,
                format,
            );
            self.generation += 1;
            log::trace!("framebuffer replaced: {width}x{height} {format:?}, generation {}", self.generation);
            self.view = view;
            std::mem::replace(&mut self.texture, texture).destroy();
            true
        } else{
            false
        }
    }

    /// Records a replacement of the given size, without touching the current
    /// texture, overwriting any earlier pending one.
    ///
    /// A `None` format keeps the earlier pending request's format, or
    /// otherwise the current texture's.
    pub(crate) fn reconfigure(
        &mut self,
        width: u32,
        height: u32,
        format: Option<wgpu::TextureFormat>,
    ) {
        let format = format
            .or(self.pending.as_ref().map(|p| p.format))
            .unwrap_or(self.texture.format());
        self.pending = Some(FramebufferParams { width, height, format });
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
    let texture = device.create_texture(&wgpu::TextureDescriptor{
        label: Some("Cart Framebuffer Tex"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let view = texture.create_view(&wgpu::TextureViewDescriptor{
        label: Some("Cart Framebuffer View"),
        ..wgpu::TextureViewDescriptor::default()
    });

    (texture, view)
}
