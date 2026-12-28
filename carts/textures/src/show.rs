//! Uploads a loaded texture, and draws its layers and mip levels.

use geeb::{CartCtx, wgpu};
use geeb_textures::Target;

use crate::load::Loaded;

/// What draws every texture. They're all bound as 2D arrays, so one pipeline does.
pub(crate) struct Show {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
}

/// A texture on the GPU, ready to be shown.
pub(crate) struct Shown {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

impl Drop for Shown {
    fn drop(&mut self) {
        // Otherwise the browser keeps it until it next collects garbage, and the run makes hundreds.
        self.texture.destroy();
    }
}

impl Show {
    pub(crate) fn new(ctx: &CartCtx<'_>) -> Self {
        let device = ctx.device();
        let shader = device.create_shader_module(wgpu::include_wgsl!("show.wgsl"));
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shown texture"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                ),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("show"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("show"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(ctx.framebuffer().texture().format().into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shown texture"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("show"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, layout, sampler, params }
    }

    /// Uploads a loaded texture, a mip level at a time.
    ///
    /// wgpu's `create_texture_with_data` writes every layer of every level on its own instead.
    pub(crate) fn upload(&self, ctx: &CartCtx<'_>, loaded: &Loaded) -> Shown {
        let [width, height, layers] = loaded.size;
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: layers };
        let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("shown texture"),
            size,
            mip_level_count: loaded.mip_levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: loaded.format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let block_bytes = loaded.format.block_copy_size(None).expect("a colour format's blocks have a size");
        let (block_width, block_height) = loaded.format.block_dimensions();
        let mut rest = &loaded.bytes[..];
        for mip_level in 0..loaded.mip_levels {
            // The smallest levels are less than a block, and are written as a whole one.
            let level = size.mip_level_size(mip_level, wgpu::TextureDimension::D2).physical_size(loaded.format);
            let bytes_per_row = level.width / block_width * block_bytes;
            let rows = level.height / block_height;
            let (bytes, after) = rest.split_at(bytes_per_row as usize * rows as usize * layers as usize);
            rest = after;
            ctx.queue().write_texture(
                wgpu::TexelCopyTextureInfo { mip_level, ..texture.as_image_copy() },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(rows),
                },
                level,
            );
        }
        if loaded.target == Target::Cubemap {
            // It's shown as layers, but it has to work as a cubemap, which this checks.
            drop(texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..wgpu::TextureViewDescriptor::default()
            }));
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..wgpu::TextureViewDescriptor::default()
        });
        let group = ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shown texture"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        Shown { texture, group }
    }

    /// Clears the framebuffer to `background`, and draws a texture over it if there is one.
    pub(crate) fn draw(&self, ctx: &mut CartCtx<'_>, background: wgpu::Color, shown: Option<&Shown>) {
        let view = ctx.framebuffer();
        if let Some(shown) = shown {
            let screen = [view.texture().width() as f32, view.texture().height() as f32].map(f32::to_le_bytes);
            let counts = [shown.texture.depth_or_array_layers(), shown.texture.mip_level_count()].map(u32::to_le_bytes);
            ctx.queue().write_buffer(&self.params, 0, &[screen, counts].concat().concat());
        }
        let mut pass = ctx.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("show"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(background), store: wgpu::StoreOp::Store },
            })],
            ..wgpu::RenderPassDescriptor::default()
        });
        if let Some(shown) = shown {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &shown.group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
