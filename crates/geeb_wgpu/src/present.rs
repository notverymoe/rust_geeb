//! The present: drawing the virtual framebuffer onto the surface, encoded
//! for the surface's format.

use crate::{Frame, frame_buffer::FrameBuffer};

#[cfg(test)]
mod tests;

/// The present shader: a full-screen triangle that samples the framebuffer,
/// clamps it and encodes it.
const SHADER_SOURCE: wgpu::ShaderModuleDescriptor = wgpu::include_wgsl!("present.wgsl");

/// Who applies the sRGB encoding when the framebuffer is presented.
///
/// Matched exhaustively wherever it's used, so a new encoding (milestone 4's
/// HDR ones) fails to compile until the present handles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresentEncoding {
    /// The surface's format is `*Srgb`, so the hardware encodes on write and
    /// the shader writes linear light.
    HardwareSrgb,

    /// The surface's format is plain unorm, so the shader encodes, with the
    /// exact inverse of the hardware's sRGB decode. Used on web, where
    /// canvases offer no sRGB formats.
    SoftwareSrgb,
}

/// How the present writes to the current surface: the format it renders
/// into, and who encodes (D7).
///
/// Only surface configuration creates one, and each [`Frame`] carries the
/// one its surface was configured with. The [`Presenter`] rebuilds its
/// pipeline whenever the target changes. Carts never see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PresentTarget {
    /// The format of the view the present renders into, which is also the
    /// pipeline's colour target format.
    pub(crate) format: wgpu::TextureFormat,

    /// Who applies the sRGB encoding.
    pub(crate) encoding: PresentEncoding,
}

/// The virtual framebuffer, and the pass that draws it onto the surface.
///
/// GEEB creates one along with the cart and keeps it as long as the GPU, so
/// the framebuffer survives surface loss. Carts only ever see the
/// framebuffer's view, through the runtime.
///
/// Each run goes through [`prepare`](Self::prepare) before the cart is
/// called, then [`record`](Self::record) once the cart has drawn. `prepare`
/// is the only place the framebuffer is replaced and the present's GPU
/// objects are rebuilt, so the order of those steps is fixed here rather than
/// left to the runtime.
///
/// The layouts, shader and sampler are created once. The bind group is
/// tagged with the framebuffer's generation, and the pipeline with its
/// `PresentTarget`, and each is rebuilt when its tag goes stale.
pub struct Presenter {
    /// The present shader, compiled once and shared by every pipeline.
    pub(crate) shader: wgpu::ShaderModule,

    /// The layout of every present bind group: a filterable texture and a
    /// filtering sampler.
    pub(crate) bind_group_layout: wgpu::BindGroupLayout,

    /// The layout of every present pipeline: just the bind group above.
    pub(crate) pipeline_layout:   wgpu::PipelineLayout,

    /// Nearest when magnifying, linear when minifying.
    ///
    /// The framebuffer has a single mip level, so `textureSample` chooses by
    /// the screen-space derivative alone: upscaling gives nearest, which is
    /// pixel-exact at integer scales, and downscaling below the framebuffer's
    /// size gives the bilinear fallback. One sampler covers both, with no
    /// flag and no pipeline rebuild on resize. Addressing clamps to the edge.
    pub(crate) sampler:  wgpu::Sampler,

    /// The framebuffer the cart renders into.
    pub(crate) frame_buffer: FrameBuffer,

    /// The bind group for the current framebuffer, or `None` until the first
    /// `prepare` with a frame.
    pub(crate) binding:  Option<PresentBinding>,

    /// The pipeline for the current [`PresentTarget`], or `None` until the
    /// first `prepare` with a frame.
    pub(crate) pipeline: Option<PresentPipeline>,
}

impl Presenter {

    /// Creates the presenter, with a framebuffer of the given size and
    /// format.
    ///
    /// The framebuffer is created straight away, at generation 0, so the cart
    /// can render into it from init. The bind group and pipeline wait for the
    /// first [`prepare`](Self::prepare) with a frame, because the pipeline
    /// depends on the surface's `PresentTarget`.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        width: u32, 
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Self {

        let frame_buffer = FrameBuffer::new(device, width, height, format, 0);

        let shader = device.create_shader_module(SHADER_SOURCE);

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GEEB framebuffer present bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GEEB framebuffer present pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor{
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            shader,
            bind_group_layout,
            pipeline_layout,
            sampler,
            frame_buffer,
            binding: None,
            pipeline: None,
        }
    }

    /// Asks for the framebuffer to be replaced with one of a new size, and
    /// optionally a new format.
    ///
    /// This only records the request: the current framebuffer stays valid
    /// until the next [`prepare`](Self::prepare), which replaces it. Several
    /// requests before then collapse into one, and the last one wins. A
    /// `None` format keeps the format of an earlier pending request, or
    /// otherwise the current framebuffer's.
    pub fn reconfigure(
        &mut self,
        width: u32,
        height: u32,
        format: Option<wgpu::TextureFormat>,
    ) {
        self.frame_buffer.reconfigure(width, height, format);
    }

    /// Returns the framebuffer the cart renders into.
    #[must_use]
    pub const fn frame_buffer(&self) -> &FrameBuffer {
        &self.frame_buffer
    }

    /// Gets the presenter ready for a run.
    ///
    /// Call this at the start of every run, before the cart is called, with
    /// the run's frame if it has one. It applies a pending
    /// [`reconfigure`](Self::reconfigure), replacing the framebuffer and
    /// destroying the old texture. With a frame, it also rebuilds the bind
    /// group if the framebuffer was replaced, and the pipeline if the frame's
    /// `PresentTarget` differs from the last one. Without a frame, those
    /// wait for the next run that has one.
    ///
    /// No command encoder may hold unsubmitted work that uses the
    /// framebuffer when this is called. If a reconfigure is pending, that
    /// work refers to the texture destroyed here, so its submit fails
    /// validation, which is fatal. Work that's already submitted is
    /// unaffected: wgpu frees the texture once the GPU is done with it.
    /// 
    /// Returns if the framebuffer texture/view was actually reconfigured
    pub fn prepare(
        &mut self, 
        device:  &wgpu::Device,
        frame:   Option<&Frame<'_>>,
    ) -> bool {
        let result = self.frame_buffer.apply(device);
        if let Some(frame) = frame {
            self.initialize_for(device, frame.present_target());
        }
        result
    }

    /// Records the present pass into `encoder`: it clears the frame's texture
    /// to black and draws the framebuffer over the whole of it.
    ///
    /// Record this after the cart's work, in the same submit, so the present
    /// sees everything the cart drew. Call [`prepare`](Self::prepare) with the
    /// same frame first, so the bind group and pipeline match the current
    /// framebuffer and surface.
    ///
    /// # Panics
    ///
    /// Panics if `prepare` has never been called with a frame, so there's no
    /// bind group or pipeline yet.
    pub fn record(
        &mut self,
        encoder: &mut wgpu::CommandEncoder, 
        frame:   &Frame<'_>,
    ) {
        let Some(pipeline) = &self.pipeline else { unreachable!("Self::prepare should be called to initialize the pipeline") };
        let Some(binding ) = &self.binding  else { unreachable!("Self::prepare should be called to initialize the bindings") };
        
        let view = &frame.create_view();
        
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GEEB present pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });

        let (vp_x, vp_y, vp_w, vp_h) = calculate_viewport(
            view.texture().width()  as f32,
            view.texture().height() as f32,
            self.frame_buffer.texture.width()  as f32,
            self.frame_buffer.texture.height() as f32,
            true
        );
        pass.set_viewport(vp_x, vp_y, vp_w, vp_h, 0.0, 1.0);

        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

}

impl Presenter {

    /// Rebuilds whatever is stale for `present_target`: the bind group if
    /// its generation no longer matches the framebuffer's, and the pipeline
    /// if it was built for a different target.
    fn initialize_for(
        &mut self, 
        device: &wgpu::Device,
        present_target: PresentTarget
    ) {
        if self.binding.as_ref().map(|b| b.generation) != Some(self.frame_buffer.generation) {
            log::trace!("present bind group rebuilt for framebuffer generation {}", self.frame_buffer.generation);
            self.binding = Some(PresentBinding::new(
                device, 
                &self.bind_group_layout,
                &self.sampler,
                &self.frame_buffer,
            ));
        }

        if self.pipeline.as_ref().map(|p| p.present_target) != Some(present_target) {
            log::trace!("present pipeline rebuilt for {present_target:?}");
            self.pipeline = Some(PresentPipeline::new(
                device, 
                &self.shader,
                &self.pipeline_layout, 
                present_target,
            ));
        }

    }

}

/// A present pipeline, built for one [`PresentTarget`].
pub(crate) struct PresentPipeline {
    /// The pipeline.
    pipeline: wgpu::RenderPipeline,

    /// The target it was built for, compared on each `prepare`.
    present_target: PresentTarget,
}

impl PresentPipeline {

    /// Builds the present pipeline for `present_target`.
    ///
    /// The target's encoding sets the shader's `TARGET_ENCODING` override,
    /// and its format is the colour target's format. There's no blending: the
    /// present overwrites the whole surface.
    pub(crate) fn new(
        device: &wgpu::Device, 
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout, 
        present_target: PresentTarget,
    ) -> Self {
        let compilation_options = wgpu::PipelineCompilationOptions{
            constants: &[
                ("TARGET_ENCODING", match present_target.encoding {
                    PresentEncoding::HardwareSrgb => 0.0,
                    PresentEncoding::SoftwareSrgb => 1.0,
                })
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


/// The present's bind group, for one generation of the framebuffer.
pub(crate) struct PresentBinding {
    /// The framebuffer's view and the present sampler.
    bind_group: wgpu::BindGroup,

    /// The framebuffer generation whose view this binds, compared on each
    /// `prepare`.
    generation: u64,
}

impl PresentBinding {

    /// Binds the current view of `frame_buffer` and `sampler`, tagged with
    /// the framebuffer's generation.
    pub(crate) fn new(
        device:       &wgpu::Device, 
        layout:       &wgpu::BindGroupLayout, 
        sampler:      &wgpu::Sampler,
        frame_buffer: &FrameBuffer,
    ) -> Self {
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("GEEB framebuffer present bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&frame_buffer.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self { bind_group, generation: frame_buffer.generation }
    }

}

fn calculate_viewport(
    dst_w: f32,
    dst_h: f32,
    src_w: f32,
    src_h: f32,
    integer_scale: bool,
) -> (f32, f32, f32, f32) {
    let mut scale = f32::min(dst_w/src_w, dst_h/src_h);
    if integer_scale && scale > 1.0 {
        scale = scale.floor();
    }
    let vp_w = (scale * src_w).round().max(1.0);
    let vp_h = (scale * src_h).round().max(1.0);
    (
        ((dst_w - vp_w) / 2.0).floor(),
        ((dst_h - vp_h) / 2.0).floor(),
        vp_w,
        vp_h,
    )
}