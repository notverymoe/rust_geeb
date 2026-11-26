//! The virtual framebuffer, and the pass that draws it onto the surface.

use geeb_wgpu::Frame;
use wgpu::RenderPipelineDescriptor;

use crate::cart::Framebuffer;

/// The present shader: a full-screen triangle that loads the framebuffer and
/// encodes it as sRGB.
const SHADER_SOURCE: wgpu::ShaderModuleDescriptor = wgpu::include_wgsl!("present_pipeline.wgsl");

/// The virtual framebuffer and everything needed to present it.
///
/// It's created with the cart and lives as long as the GPU. Only the pipeline
/// depends on the surface, so the framebuffer and bind group survive surface
/// loss.
#[derive(Debug)]
pub(crate) struct PresentState {
    /// The framebuffer the cart renders into.
    pub(crate) framebuffer: Framebuffer,

    /// The pipeline layout, created once with an explicit bind group layout so
    /// that every pipeline built from it accepts the same bind group.
    pub(crate) layout: wgpu::PipelineLayout,

    /// Binds the framebuffer for the present shader to read.
    pub(crate) bind_group: wgpu::BindGroup,

    /// The pipeline for the current surface format, built on the first present
    /// and rebuilt whenever the format changes.
    pub(crate) pipeline: Option<PresentPipeline>,
}

impl PresentState {

    /// Creates the framebuffer, its bind group and the pipeline layout.
    ///
    /// The framebuffer is `Rgba16Float` at a fixed 640×360. The pipeline is
    /// built later, once the surface format is known.
    pub(crate) fn new(device: &wgpu::Device) -> Self {

        let texture = device.create_texture(&wgpu::TextureDescriptor{
            label: Some("Cart Framebuffer"),
            size: wgpu::Extent3d { width: 640, height: 360, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let view = texture.create_view(&wgpu::TextureViewDescriptor{
            label: Some("Cart Framebuffer View"),
            ..wgpu::TextureViewDescriptor::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GEEB framebuffer present bind group layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GEEB framebuffer present bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GEEB framebuffer present pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });

        Self {
            framebuffer: Framebuffer { texture, view },
            layout,
            bind_group,
            pipeline: None,
        }

    }

    /// Records the pass that draws the framebuffer onto the frame's surface
    /// texture.
    ///
    /// The framebuffer is stretched over the whole texture with nearest
    /// sampling, clamped to 0 to 1, and encoded as sRGB. The pipeline is
    /// rebuilt first if the surface format has changed.
    pub(crate) fn record(&mut self, encoder: &mut wgpu::CommandEncoder, frame: &Frame<'_>) {
        let texture = &frame.texture().texture;
        let format = texture.format();
        let pipeline = match &mut self.pipeline {
            Some(pipeline) if pipeline.format == format => pipeline,
            slot => slot.insert(PresentPipeline::new(frame.device(), &self.layout, format)),
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GEEB present pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

}

/// The present pipeline for one surface format.
#[derive(Debug)]
pub(crate) struct PresentPipeline {
    /// The pipeline, targeting `format`.
    pub(crate) pipeline: wgpu::RenderPipeline,

    /// The surface format the pipeline was built for.
    pub(crate) format: wgpu::TextureFormat,
}

impl PresentPipeline {

    /// Builds the present pipeline for surfaces of `frame_format`.
    ///
    /// The format is expected to be a plain `Unorm` format, because the
    /// shader does the sRGB encoding itself.
    pub(crate) fn new(device: &wgpu::Device, layout: &wgpu::PipelineLayout, frame_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(SHADER_SOURCE);

        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor{
            label: Some("GEEB framebuffer present pipeline"),
            cache: None,
            layout: Some(layout),
            depth_stencil: None,
            fragment: Some(wgpu::FragmentState{
                module: &shader,
                entry_point: None,
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState{
                    format: frame_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            vertex: wgpu::VertexState{
                module: &shader,
                entry_point: None,
                compilation_options: wgpu::PipelineCompilationOptions::default(),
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

        Self { pipeline, format: frame_format }
    }

}