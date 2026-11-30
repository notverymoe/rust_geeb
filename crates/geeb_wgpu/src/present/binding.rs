//! The present's bind group, one per framebuffer generation.

use crate::framebuffer::Framebuffer;

/// The present's bind group, for one generation of the framebuffer.
pub(super) struct PresentBinding {
    /// The framebuffer's view and the present sampler.
    pub(super) bind_group: wgpu::BindGroup,

    /// The framebuffer generation whose view this binds, compared on each
    /// `prepare`.
    pub(super) generation: u64,
}

impl PresentBinding {

    /// Binds the current view of `framebuffer` and `sampler`, tagged with
    /// the framebuffer's generation.
    pub(super) fn new(
        device:      &wgpu::Device,
        layout:      &wgpu::BindGroupLayout,
        sampler:     &wgpu::Sampler,
        framebuffer: &Framebuffer,
    ) -> Self {
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GEEB framebuffer present bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(framebuffer.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self { bind_group, generation: framebuffer.generation() }
    }

}
