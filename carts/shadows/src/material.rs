//! The one surface material every face wears: a carpet's colour and normal
//! maps (Carpet003 from ambientCG, CC0), 2048² with every mip level, in the
//! cart's `data` folder. `make-textures.py` makes them from the originals.
//!
//! They're Basis Universal, which becomes whichever compressed format the
//! device takes, at a quarter of the memory of plain pixels. They arrive in
//! two steps, and nothing waits for either:
//!
//! 1. A job ([`load`]) reads and transcodes both files.
//! 2. Each frame uploads a little more of them
//!    ([`upload_next`](Material::upload_next)), from the smallest mip level
//!    up, so the carpet starts as a blur and sharpens.
//!
//! Until the first of it is there, every face wears the maps' average.
//!
//! The normal map is the DirectX-convention one: green points along +v,
//! which runs down the image, as WebGPU's texture coordinates do.

use geeb::{
    CartCtx,
    files::{Files, path::Path},
    jobs::JobHandle,
    time::Duration,
    wgpu,
};
use geeb_textures::{
    CompressedFormat, CompressedLoadDescriptor, CompressedTarget, ImageSource, Limits, TextureLoad, load_compressed,
};
use geeb_util_wgpu::{TextureUpload, TextureUploadQueue, UploadRate};

/// The colour map's file, sRGB.
const COLOUR: (&str, CompressedFormat) = ("/data/carpet_colour.ktx2", CompressedFormat::RgbaSrgb);

/// The normal map's file. It holds x and y, from [-1, 1] mapped to [0, 1], and
/// the shader works z out.
const NORMAL: (&str, CompressedFormat) = ("/data/carpet_normal.ktx2", CompressedFormat::Rg);

/// The carpet's average colour, to wear until the maps arrive, as
/// `make-textures.py` prints it.
const FLAT_COLOUR: [u8; 4] = [168, 169, 170, 255];

/// A normal straight out of the surface.
const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];

/// The most samples anisotropic filtering takes along a pixel's footprint,
/// which keeps floors seen at a glancing angle sharp into the distance.
const ANISOTROPY: u16 = 8;

/// Both maps, loaded and ready to upload.
pub(crate) struct Maps {
    colour: TextureLoad,
    normal: TextureLoad,
}

/// Starts loading both maps in a job. An error says which file and why.
pub(crate) fn load(ctx: &CartCtx<'_>) -> JobHandle<Result<Maps, String>> {
    let limits = Limits::from(ctx.device());
    ctx.spawn(move |job| async move {
        Ok(Maps {
            colour: load_map(job.files(), limits, COLOUR).await?,
            normal: load_map(job.files(), limits, NORMAL).await?,
        })
    })
}

/// Loads the file at `path`, in the device's own format for `format`.
async fn load_map(
    files: Files,
    limits: Limits,
    (path, format): (&str, CompressedFormat),
) -> Result<TextureLoad, String> {
    let source = ImageSource::Path(Path::new(path));
    let descriptor = CompressedLoadDescriptor::new(limits, CompressedTarget::D2, format, source);
    load_compressed(Some(files), descriptor).await.map_err(|error| error.to_string())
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
                view_dimension: wgpu::TextureViewDimension::D2,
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
            flat(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb, FLAT_COLOUR),
            flat(device, queue, wgpu::TextureFormat::Rgba8Unorm, FLAT_NORMAL),
        ];
        let group = bind(device, &layout, &sampler, &views);
        let uploads = TextureUploadQueue::new(upload_rate());
        Self { layout, group, sampler, views, uploads }
    }

    /// Starts uploading `maps`, which [`upload_next`](Self::upload_next) goes
    /// on with.
    pub(crate) fn set_maps(&mut self, device: &wgpu::Device, maps: Maps) {
        for (key, (map, label)) in
            [(maps.colour, "carpet colour"), (maps.normal, "carpet normal")].into_iter().enumerate()
        {
            let upload = map.into_upload(device, label).expect("a load gives whole mip levels");
            self.uploads.push(key, 0, upload);
        }
    }

    /// Whether the maps are still being uploaded.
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
        }
        self.group = bind(device, &self.layout, &self.sampler, &self.views);
        if !self.is_uploading() {
            log::info!("shadows: material uploaded");
        }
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

/// Returns a view of a texture of one texel.
fn flat(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, texel: [u8; 4]) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("flat material"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2),
    };
    let mut upload = TextureUpload::new(device, &descriptor, texel).expect("it's the size of its texels");
    upload.write_next(queue, usize::MAX);
    upload.ready_view().expect("all of it was uploaded")
}

/// How fast the maps are uploaded: the default rate, or as many KiB a second
/// as `SHADOWS_UPLOAD` says, such as 1000 to watch them sharpen. A web build uses
/// what it was set to while building.
fn upload_rate() -> UploadRate {
    let built_with = option_env!("SHADOWS_UPLOAD").filter(|_| cfg!(target_arch = "wasm32")).map(str::to_owned);
    let Some(value) = std::env::var("SHADOWS_UPLOAD").ok().or(built_with) else { return UploadRate::default() };
    match value.parse::<u32>() {
        // With no overhead, so that a slow rate is all spent on what shows.
        Ok(kib) if kib > 0 => {
            UploadRate { bytes_per_second: u64::from(kib) << 10, write_overhead: 0, ..UploadRate::default() }
        }
        _ => {
            log::warn!("shadows: SHADOWS_UPLOAD {value:?} isn't a positive number of KiB a second");
            UploadRate::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geeb_textures::CompressionSupport;

    /// Both files load on every kind of device, with a full mip chain.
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
                    CompressedLoadDescriptor::new(limits, CompressedTarget::D2, format, ImageSource::Bytes(&file));
                let map = pollster::block_on(load_compressed(None, descriptor)).expect("the map loads");
                assert_eq!((map.size, map.mip_levels), ([2048, 2048, 1], 12), "{path}");
            }
        }
    }
}
