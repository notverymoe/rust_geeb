//! The present's render pipeline, one per [`PresentTarget`].

use super::target::PresentTarget;

/// A present pipeline, built for one [`PresentTarget`].
pub(super) struct PresentPipeline {
    /// The pipeline.
    pub(super) pipeline: wgpu::RenderPipeline,

    /// The target it was built for, compared on each `prepare`.
    pub(super) present_target: PresentTarget,
}

impl PresentPipeline {

    /// Builds the present pipeline for `present_target`.
    ///
    /// The target's encoding sets the shader's `TARGET_ENCODING` override,
    /// and its format is the colour target's format. There's no blending: the
    /// present overwrites the whole surface.
    pub(super) fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        present_target: PresentTarget,
    ) -> Self {
        let compilation_options = wgpu::PipelineCompilationOptions{
            constants: &[
                ("TARGET_ENCODING", f64::from(present_target.encoding.shader_constant()))
            ],
            ..wgpu::PipelineCompilationOptions::default()
        };

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
            label: Some("GEEB framebuffer present pipeline"),
            cache: None,
            layout: Some(layout),
            depth_stencil: None,
            fragment: Some(wgpu::FragmentState{
                module,
                entry_point: None,
                compilation_options: compilation_options.clone(),
                targets: &[Some(wgpu::ColorTargetState{
                    format: present_target.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            vertex: wgpu::VertexState{
                module,
                entry_point: None,
                compilation_options,
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                polygon_mode: wgpu::PolygonMode::Fill,
                ..Default::default()
            },
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
        });

        Self { pipeline, present_target }
    }

}
