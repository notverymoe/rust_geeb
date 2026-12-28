//! The one surface material every face wears: a carpet's colour and normal
//! maps (Carpet004 from ambientCG, CC0), baked from their 1024² originals
//! down to 512², 8-bit RGB, in the cart's `data` folder.
//!
//! - **The colour map** is the surface's albedo, sRGB-encoded.
//! - **The normal map** stores, per texel, a direction the surface's
//!   normal is bent by, in the surface's own frame: x along the texture's
//!   u, y along v, z straight out. Lighting with the bent normal makes a
//!   flat face shade as if bumpy, for no geometry.
//!
//! A texture seen far away covers many texels per pixel, and reading just
//! one of them shimmers as the view moves. *Mipmaps* fix that: a chain of
//! copies, each half the size of the one before, averaged down, so the GPU
//! reads the copy whose texels are about a pixel apart.
//!
//! A job ([`load`]) reads and decodes both maps, and builds their full mip
//! chains, since the files hold none and wgpu doesn't generate them. Until
//! it's done, every face wears the maps' average. Each level halves the one
//! above with a 2×2 box filter: colour is averaged in linear light rather
//! than in its sRGB encoding, which would darken it level by level, and
//! normals are averaged as vectors and renormalised.
//!
//! The normal map is the DirectX-convention one: green points along +v,
//! which runs down the image, as WebGPU's texture coordinates do.

use geeb::{
    CartCtx,
    files::{Files, path::Path},
    jobs::{JobHandle, yield_if_due},
    wgpu,
};
use geeb_textures::{Format, ImageSource, Limits, Target, TexMapRgba, TextureLoadDescriptor};
use glam::Vec3;

/// One of the material's maps: where it is, and how its mips are averaged.
struct Map {
    path: &'static str,
    format: Format,
    /// Takes a stored component, from 0 to 1, into the space its mips are
    /// averaged in.
    decode: fn(f32) -> f32,
    /// Applied to every texel, the image's own included, before the level
    /// below averages it.
    finish: fn(Vec3) -> Vec3,
    /// Takes a texel back to stored components.
    encode: fn(Vec3) -> Vec3,
}

/// The colour map, sRGB.
const COLOUR: Map = Map {
    path: "/data/carpet_colour.png",
    format: Format::Rgba8UnormSrgb(TexMapRgba::RGB),
    decode: srgb_to_linear,
    finish: |texel| texel,
    encode: |texel| texel.map(linear_to_srgb),
};

/// The tangent-space normal map, each component mapped from [-1, 1] to
/// [0, 1].
const NORMAL: Map = Map {
    path: "/data/carpet_normal.png",
    format: Format::Rgba8Unorm(TexMapRgba::RGB),
    decode: |c| c * 2.0 - 1.0,
    finish: |texel| texel.normalize_or(Vec3::Z),
    encode: |texel| texel * 0.5 + 0.5,
};

/// The most samples anisotropic filtering takes along a pixel's footprint,
/// which keeps floors seen at a glancing angle sharp into the distance.
const ANISOTROPY: u16 = 8;

/// Both maps' mip chains, ready to upload.
pub(crate) struct Maps {
    colour: Vec<Level>,
    normal: Vec<Level>,
}

impl Maps {
    /// Returns one texel for each map, to wear until they're loaded: the
    /// carpet's average colour, and a normal straight out of the surface.
    fn flat() -> Self {
        let level = |texel| vec![Level { side: 1, bytes: Vec::from(texel) }];
        Self { colour: level([130, 131, 132, 255]), normal: level([128, 128, 255, 255]) }
    }
}

/// One mip level, square, four bytes a texel.
struct Level {
    side: u32,
    bytes: Vec<u8>,
}

/// Starts loading both maps in a job. An error says which file and why.
pub(crate) fn load(ctx: &CartCtx<'_>) -> JobHandle<Result<Maps, String>> {
    let limits = Limits::from(ctx.device());
    ctx.spawn(move |job| async move {
        let source = |map: &Map| ImageSource::Path(Path::new(map.path));
        Ok(Maps {
            colour: load_map(Some(job.files()), limits, &COLOUR, source(&COLOUR)).await?,
            normal: load_map(Some(job.files()), limits, &NORMAL, source(&NORMAL)).await?,
        })
    })
}

/// Loads `map` from `source`, and returns its mip chain. The image has to be
/// square, with a power-of-two side, so that every level halves exactly.
async fn load_map(
    files: Option<Files>,
    limits: Limits,
    map: &Map,
    source: ImageSource<'_>,
) -> Result<Vec<Level>, String> {
    let descriptor = TextureLoadDescriptor::new(limits, Target::D2, map.format, [source]);
    let texture = geeb_textures::load(files, descriptor).await.map_err(|error| error.to_string())?;
    let [width, height, _] = texture.size;
    if width != height || !width.is_power_of_two() {
        return Err(format!("{} is {width}×{height}, not a square power of two", map.path));
    }
    let bytes = texture.data.read().await.map_err(|error| error.to_string())?;
    Ok(mip_chain(width, &bytes, map).await)
}

/// The material's textures and sampler, bound as one group.
pub(crate) struct Material {
    pub(crate) layout: wgpu::BindGroupLayout,
    pub(crate) group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
}

impl Material {
    /// Creates the material, wearing the maps' average until
    /// [`set_maps`](Self::set_maps).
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
        let group = bind(device, queue, &layout, &sampler, &Maps::flat());
        Self { layout, group, sampler }
    }

    /// Uploads `maps`, for the material to wear from the next pass on.
    pub(crate) fn set_maps(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, maps: &Maps) {
        self.group = bind(device, queue, &self.layout, &self.sampler, maps);
    }
}

/// Uploads `maps` and binds them with `sampler`.
fn bind(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    maps: &Maps,
) -> wgpu::BindGroup {
    let colour = upload(device, queue, "carpet colour", wgpu::TextureFormat::Rgba8UnormSrgb, &maps.colour);
    let normal = upload(device, queue, "carpet normal", wgpu::TextureFormat::Rgba8Unorm, &maps.normal);
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("material"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&normal) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

/// Returns the mip chain of `map`'s pixels, four bytes a texel, from the
/// image itself down to a single texel. Yields between rows when its time is
/// up.
async fn mip_chain(side: u32, bytes: &[u8], map: &Map) -> Vec<Level> {
    let mut texels = Vec::with_capacity((side * side) as usize);
    for row in bytes.as_chunks::<4>().0.chunks(side as usize) {
        texels.extend(row.iter().map(|&[r, g, b, _]| {
            let stored = Vec3::from_array([r, g, b].map(|c| f32::from(c) / 255.0));
            (map.finish)(stored.map(map.decode))
        }));
        yield_if_due().await;
    }

    let mut chain = vec![to_level(side, &texels, map).await];
    let mut above_side = side;
    while above_side > 1 {
        let side = above_side / 2;
        let texel = |x: u32, y: u32| texels[(y * above_side + x) as usize];
        let mut below = Vec::with_capacity((side * side) as usize);
        for y in (0..above_side).step_by(2) {
            below.extend(
                (0..above_side).step_by(2).map(|x| {
                    (map.finish)((texel(x, y) + texel(x + 1, y) + texel(x, y + 1) + texel(x + 1, y + 1)) / 4.0)
                }),
            );
            yield_if_due().await;
        }
        chain.push(to_level(side, &below, map).await);
        texels = below;
        above_side = side;
    }
    chain
}

/// Returns `texels` as `map` stores them.
async fn to_level(side: u32, texels: &[Vec3], map: &Map) -> Level {
    let mut bytes = Vec::with_capacity(texels.len() * 4);
    for row in texels.chunks(side as usize) {
        bytes.extend(row.iter().flat_map(|&texel| to_bytes((map.encode)(texel))));
        yield_if_due().await;
    }
    Level { side, bytes }
}

/// Uploads a mip chain as a texture of `format`.
fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: wgpu::TextureFormat,
    chain: &[Level],
) -> wgpu::TextureView {
    let size = |side| wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: size(chain[0].side),
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (mip_level, level) in chain.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip_level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &level.bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * level.side), rows_per_image: None },
            size(level.side),
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// A texel's four bytes, from components between 0 and 1, alpha 1.
fn to_bytes(texel: Vec3) -> [u8; 4] {
    let [r, g, b] = texel.to_array().map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    [r, g, b, u8::MAX]
}

/// An sRGB-encoded component in linear light.
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// A component in linear light, sRGB-encoded.
fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geeb_textures::CompressionSupport;

    /// Loads a map from the cart's data folder.
    fn load(map: &Map) -> Vec<Level> {
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let file = std::fs::read(format!("{}{}", env!("CARGO_MANIFEST_DIR"), map.path)).expect("the map is there");
        pollster::block_on(load_map(None, limits, map, ImageSource::Bytes(&file))).expect("the map loads")
    }

    /// Both maps load, and every chain runs down to one texel.
    #[test]
    fn the_maps_load_into_full_chains() {
        for map in [COLOUR, NORMAL] {
            let sides: Vec<u32> = load(&map).iter().map(|level| level.side).collect();
            assert_eq!(sides, [512, 256, 128, 64, 32, 16, 8, 4, 2, 1], "{}", map.path);
        }
    }

    /// What's worn until the maps load is their last level, their average, so
    /// nothing flashes as they arrive.
    #[test]
    fn the_flat_colour_is_the_average() {
        let chain = load(&COLOUR);
        let average = &chain.last().expect("a chain has levels").bytes;
        assert!(average.iter().zip(&Maps::flat().colour[0].bytes).all(|(a, b)| a.abs_diff(*b) <= 1), "{average:?}");
    }

    /// Black and white texels average to half the light, not half the
    /// encoding: sRGB 188, not 128.
    #[test]
    fn colour_averages_in_linear_light() {
        let (black, white) = ([0, 0, 0, 255], [255; 4]);
        let chain = pollster::block_on(mip_chain(2, &[black, white, white, black].concat(), &COLOUR));
        assert_eq!(chain[1].bytes, [188, 188, 188, 255]);
    }

    /// Every level of the normal map holds unit normals, to within what 8
    /// bits can store.
    #[test]
    fn normals_stay_unit_length() {
        for level in load(&NORMAL) {
            for &[r, g, b, _] in level.bytes.as_chunks::<4>().0 {
                let normal = Vec3::from_array([r, g, b].map(|c| (NORMAL.decode)(f32::from(c) / 255.0)));
                assert!((normal.length() - 1.0).abs() < 0.01, "{normal} at side {}", level.side);
            }
        }
    }

    /// The conversions to and from sRGB undo each other.
    #[test]
    fn srgb_round_trips() {
        for i in 0..=255_u8 {
            let c = f32::from(i) / 255.0;
            assert!((linear_to_srgb(srgb_to_linear(c)) - c).abs() < 1e-5, "{i}");
        }
    }
}
