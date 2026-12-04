//! The present's bind group, one per framebuffer generation and sampler.

use crate::framebuffer::Framebuffer;

/// The present's bind group, for one generation of the framebuffer and one
/// of the two samplers.
pub(super) struct PresentBinding {
    /// The framebuffer's view and the present sampler.
    pub(super) bind_group: wgpu::BindGroup,

    /// The framebuffer generation whose view this binds, compared on each
    /// `prepare`.
    pub(super) generation: u64,

    /// Whether this binds the bilinear sampler, compared on each `prepare`.
    pub(super) bilinear: bool,
}

impl PresentBinding {
    /// Binds the current view of `framebuffer` and `sampler`, tagged with
    /// the framebuffer's generation and whether `sampler` is the bilinear
    /// one.
    pub(super) fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        bilinear: bool,
        framebuffer: &Framebuffer,
    ) -> Self {
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GEEB framebuffer present bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(framebuffer.view()) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        Self { bind_group, generation: framebuffer.generation(), bilinear }
    }
}
