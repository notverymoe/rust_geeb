//! What surfaces wear: carpet, brick, wood and rubber
//! ([`Layer`](crate::geometry::surface::Layer)), from ambientCG (CC0), as two
//! textures of a layer for each. One bind group then holds them all, and each
//! vertex says which layer its surface reads.
//!
//! - **The colour maps** are the surfaces' albedo, sRGB-encoded.
//! - **The normal maps** store, per texel, a direction the surface's normal
//!   is bent by, in the surface's own frame: x along the texture's u, y along
//!   v, z straight out. Lighting with the bent normal makes a flat face shade
//!   as if bumpy, for no geometry.
//!
//! A texture seen far away covers many texels per pixel, and reading just
//! one of them shimmers as the view moves. *Mipmaps* fix that: a chain of
//! copies, each half the size of the one before, averaged down, so the GPU
//! reads the copy whose texels are about a pixel apart.
//!
//! The files are Basis Universal, 1024² with every mip level, which becomes
//! whichever compressed format the device takes, at a quarter of the memory
//! of plain pixels. The shadows cart's `make-textures.py` makes them. They're
//! streamed, and nothing waits for them:
//!
//! 1. A job for each file ([`load`]) reads and transcodes its mip levels up to
//!    512², hands those over, and goes on with the largest.
//! 2. Each frame uploads a little more of what's there
//!    ([`upload_next`](Material::upload_next)), from the smallest mip level
//!    up, so every surface starts as a blur and they sharpen together.
//!
//! Until the first of it is there, every surface wears its layer's average.
//!
//! The normal maps are the DirectX-convention ones: green points along +v,
//! which runs down the image, as WebGPU's texture coordinates do.

use geeb::{CartCtx, files::path::Path, time::Duration, wgpu};
use geeb_textures::{
    CompressedFormat, CompressedLoadDescriptor, CompressedTarget, ImageSource, Limits, TextureStream, load_streamed,
};
use geeb_util_wgpu::{TextureUpload, TextureUploadQueue};

use crate::settings;

/// The colour array's file, sRGB.
const COLOUR: (&str, CompressedFormat) = ("/data/materials_colour.ktx2", CompressedFormat::RgbaSrgb);

/// The normal array's file. It holds x and y, from [-1, 1] mapped to [0, 1], and
/// the shader works z out.
const NORMAL: (&str, CompressedFormat) = ("/data/materials_normal.ktx2", CompressedFormat::Rg);

/// Each layer's average colour, to wear until the maps arrive, as
/// `make-textures.py` prints them.
const FLAT_COLOURS: [[u8; 4]; 4] = [[168, 169, 170, 255], [162, 124, 102, 255], [105, 72, 39, 255], [34, 36, 38, 255]];

/// A normal straight out of the surface, for each layer.
const FLAT_NORMALS: [[u8; 4]; 4] = [[128, 128, 255, 255]; 4];

/// The most samples anisotropic filtering takes along a pixel's footprint,
/// which keeps floors seen at a glancing angle sharp into the distance.
const ANISOTROPY: u16 = 8;

/// The colour and normal maps' files, in the order of a [`Material`]'s views,
/// with what each is called.
const MAPS: [(&str, (&str, CompressedFormat)); 2] = [("materials colour", COLOUR), ("materials normal", NORMAL)];

/// The maps while they load, each by its place in [`MAPS`].
pub(crate) type Loading = [TextureStream; 2];

/// Starts loading the maps, in a job for each.
pub(crate) fn load(ctx: &CartCtx<'_>) -> Loading {
    let limits = Limits::from(ctx.device());
    MAPS.map(|(_, (path, format))| {
        let source = ImageSource::Path(Path::new(path));
        let descriptor = CompressedLoadDescriptor::new(limits, CompressedTarget::D2Array, format, source);
        ctx.spawn_detached(|job| load_streamed(Some(job.files()), descriptor))
    })
}

/// The material's textures and sampler, bound as one group.
pub(crate) struct Material {
    pub(crate) layout: wgpu::BindGroupLayout,
    pub(crate) group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    /// The colour and normal views `group` binds.
    views: [wgpu::TextureView; 2],
    /// The maps' uploads, each keyed by its place in `views`.
    uploads: TextureUploadQueue<usize>,
}

impl Material {
    /// Creates the material, wearing the maps' average until they arrive.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            // wgpu: anisotropy needs every filter linear, as above.
            anisotropy_clamp: ANISOTROPY,
            ..Default::default()
        });

        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material layout"),
            entries: &[
                texture_entry(0),
                texture_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let views = [
            flat(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, FLAT_COLOURS),
            flat(device, queue, wgpu::TextureFormat::Rgba8Unorm, FLAT_NORMALS),
        ];
        let group = bind(device, &layout, &sampler, &views);
        let uploads = TextureUploadQueue::new(settings::get().upload);
        Self { layout, group, sampler, views, uploads }
    }

    /// Starts uploading each map whose small mip levels have arrived, which
    /// [`upload_next`](Self::upload_next) goes on with, and returns whether
    /// there's more to load. A map that can't be loaded is logged, and keeps
    /// what it has.
    pub(crate) fn take_loaded(&mut self, device: &wgpu::Device, loading: &mut Loading) -> bool {
        for (key, stream) in loading.iter_mut().enumerate() {
            let label = MAPS[key].0;
            while let Some(map) = stream.try_next() {
                match map {
                    Ok(map) => {
                        let upload = map.into_upload(device, label).expect("a load gives whole mip levels");
                        self.uploads.push(key, 0, upload);
                    }
                    Err(error) => log::error!("shadows: {label} can't be loaded: {error}"),
                }
            }
        }
        !loading.iter().all(TextureStream::is_finished)
    }

    /// Whether the maps are still being uploaded, which captures and benchmarks
    /// wait for.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) const fn is_uploading(&self) -> bool {
        !self.uploads.is_empty()
    }

    /// Uploads as much more of the maps as a frame that took `dt` can, and
    /// wears the mip levels that are all there from the next pass on. Call it
    /// once a frame.
    pub(crate) fn upload_next(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, dt: Duration) {
        let ready = self.uploads.write_next(queue, dt);
        if ready.is_empty() {
            return;
        }
        // A view can't grow, so each level that arrives comes with another,
        // and the group is made again to bind it.
        for map in ready {
            self.views[map.key] = map.view;
            if map.is_finished {
                log::info!("shadows: {} uploaded", MAPS[map.key].0);
            }
        }
        self.group = bind(device, &self.layout, &self.sampler, &self.views);
    }
}

/// Binds the colour and normal `views` with `sampler`.
fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    [colour, normal]: &[wgpu::TextureView; 2],
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("material"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(colour) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(normal) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

/// Returns a view of a texture of one texel a layer.
fn flat(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    layers: [[u8; 4]; 4],
) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: layers.len() as u32 };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("flat material"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
    };
    let mut upload = TextureUpload::new(device, &descriptor, layers.concat()).expect("it's the size of its texels");
    upload.write_next(queue, usize::MAX);
    upload.ready_view().expect("all of it was uploaded")
}

#[cfg(test)]
mod tests {
    use super::*;
    use geeb_textures::{CompressionSupport, load_compressed};

    /// Both files load on every kind of device, with a full mip chain,
    /// a layer for each of the surfaces' materials.
    #[test]
    fn the_maps_load_with_every_mip_level() {
        for formats in [CompressionSupport::BC, CompressionSupport::ETC2 | CompressionSupport::ASTC] {
            let limits = Limits {
                max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
                max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
                max_texture_array_layers: None,
                max_texture_dimension_1d: None,
                max_texture_dimension_2d: None,
                max_texture_dimension_3d: None,
                compressed_formats: formats,
            };
            for (path, format) in [COLOUR, NORMAL] {
                let file = std::fs::read(format!("{}{path}", env!("CARGO_MANIFEST_DIR"))).expect("the map is there");
                let descriptor =
                    CompressedLoadDescriptor::new(limits, CompressedTarget::D2Array, format, ImageSource::Bytes(&file));
                let map = pollster::block_on(load_compressed(None, descriptor)).expect("the map loads");
                assert_eq!((map.size, map.mip_levels), ([1024, 1024, FLAT_COLOURS.len() as u32], 11), "{path}");
            }
        }
    }
}
