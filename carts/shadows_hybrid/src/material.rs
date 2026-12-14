//! The one surface material every face wears: a carpet's colour and normal
//! maps (Carpet004 from ambientCG, CC0), baked from their 1024² originals
//! down to 512², 8-bit RGB, and built into the cart.
//!
//! Both maps are decoded at start, on the main thread, and given full mip
//! chains built here, since wgpu doesn't generate mips. Each level halves
//! the one above with a 2×2 box filter: colour is averaged in linear light
//! rather than in its sRGB encoding, which would darken it level by level,
//! and normals are averaged as vectors and renormalised.
//!
//! The normal map is the DirectX-convention one: green points along +v,
//! which runs down the image, as WebGPU's texture coordinates do.

use geeb::wgpu;
use glam::Vec3;

/// The colour map, sRGB.
const COLOUR_PNG: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../shadows/textures/carpet_colour.png"));

/// The tangent-space normal map, each component mapped from [-1, 1] to
/// [0, 1].
const NORMAL_PNG: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../shadows/textures/carpet_normal.png"));

/// The most samples anisotropic filtering takes along a pixel's footprint,
/// which keeps floors seen at a glancing angle sharp into the distance.
const ANISOTROPY: u16 = 8;

/// The material's textures and sampler, bound as one group.
pub(crate) struct Material {
    pub(crate) layout: wgpu::BindGroupLayout,
    pub(crate) group: wgpu::BindGroup,
}

impl Material {
    /// Decodes both maps, builds their mip chains and uploads them.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let colour = mip_chain(decode(COLOUR_PNG, srgb_to_linear), |texel| texel);
        let colour = upload(device, queue, "carpet colour", wgpu::TextureFormat::Rgba8UnormSrgb, &colour, |texel| {
            texel.map(linear_to_srgb)
        });
        let normal = mip_chain(decode(NORMAL_PNG, |c| c * 2.0 - 1.0), |texel| texel.normalize_or(Vec3::Z));
        let normal =
            upload(device, queue, "carpet normal", wgpu::TextureFormat::Rgba8Unorm, &normal, |texel| texel * 0.5 + 0.5);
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
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("material"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&colour) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&normal) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        Self { layout, group }
    }
}

/// A square image whose side is a power of two, as texels in the space its
/// mips are averaged in.
struct Image {
    side: u32,
    texels: Vec<Vec3>,
}

/// Decodes a square 8-bit RGB PNG with a power-of-two side, mapping each
/// component, from 0 to 1, into the space its mips are averaged in. The
/// cart's own maps are all such PNGs, so anything else panics.
fn decode(png: &[u8], into: impl Fn(f32) -> f32) -> Image {
    let mut reader =
        png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("a built-in texture is a valid PNG");
    let mut bytes = vec![0; reader.output_buffer_size().expect("a built-in texture fits in memory")];
    let info = reader.next_frame(&mut bytes).expect("a built-in texture decodes");
    assert_eq!((info.color_type, info.bit_depth), (png::ColorType::Rgb, png::BitDepth::Eight));
    assert!(info.width == info.height && info.width.is_power_of_two(), "a built-in texture is a square power of two");
    bytes.truncate(info.buffer_size());
    let texels =
        bytes.as_chunks::<3>().0.iter().map(|rgb| Vec3::from_array(rgb.map(|c| into(f32::from(c) / 255.0)))).collect();
    Image { side: info.width, texels }
}

/// The image's mip chain, from the image itself down to a single texel,
/// each level a 2×2 box filter of the one above. `finish` is applied to
/// every texel, the image's own included, before the level below averages
/// it: for normals, it renormalises.
fn mip_chain(image: Image, finish: impl Fn(Vec3) -> Vec3) -> Vec<Image> {
    let top = Image { side: image.side, texels: image.texels.into_iter().map(&finish).collect() };
    let mut chain = vec![top];
    while let Some(above) = chain.last().filter(|level| level.side > 1) {
        let side = above.side / 2;
        let texel = |x: u32, y: u32| above.texels[(y * above.side + x) as usize];
        let texels = (0..side * side)
            .map(|i| {
                let (x, y) = (2 * (i % side), 2 * (i / side));
                finish((texel(x, y) + texel(x + 1, y) + texel(x, y + 1) + texel(x + 1, y + 1)) / 4.0)
            })
            .collect();
        chain.push(Image { side, texels });
    }
    chain
}

/// Uploads a mip chain as a texture of `format`, four bytes a texel, each
/// texel turned into components from 0 to 1 by `encode`. Alpha is 1.
fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    format: wgpu::TextureFormat,
    chain: &[Image],
    encode: impl Fn(Vec3) -> Vec3,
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
        let bytes: Vec<u8> = level.texels.iter().flat_map(|&texel| to_bytes(encode(texel))).collect();
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip_level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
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

    /// Both built-in maps decode, and every chain runs down to one texel.
    #[test]
    fn the_maps_decode_into_full_chains() {
        for png in [COLOUR_PNG, NORMAL_PNG] {
            let chain = mip_chain(decode(png, |c| c), |texel| texel);
            assert_eq!(chain[0].side, 512);
            assert_eq!(chain.len(), 10);
            assert_eq!(chain.last().map(|level| level.texels.len()), Some(1));
        }
    }

    /// Black and white texels average to half the light, not half the
    /// encoding: sRGB 188, not 128.
    #[test]
    fn colour_averages_in_linear_light() {
        let image = Image { side: 2, texels: [Vec3::ZERO, Vec3::ONE, Vec3::ONE, Vec3::ZERO].into() };
        let chain = mip_chain(image, |texel| texel);
        assert_eq!(to_bytes(chain[1].texels[0].map(linear_to_srgb)), [188, 188, 188, 255]);
    }

    /// Every level of the built-in normal map holds unit normals.
    #[test]
    fn normals_stay_unit_length() {
        let chain = mip_chain(decode(NORMAL_PNG, |c| c * 2.0 - 1.0), |texel| texel.normalize_or(Vec3::Z));
        for level in &chain {
            for texel in &level.texels {
                assert!((texel.length() - 1.0).abs() < 1e-5, "{texel} at side {}", level.side);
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
