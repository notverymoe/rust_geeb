//! The presentation test pattern: known linear values in the framebuffer, for
//! checking the present's sRGB encoding in a screenshot.
//!
//! The pattern is uploaded once in init, as a texture in the framebuffer's
//! own format, and copied into the framebuffer after each clear. Copying
//! rather than drawing keeps sampling out of the check, so the framebuffer
//! holds exactly the uploaded bits. Uploading only once also checks that GPU
//! resources survive the script's `destroy` and `create` steps: the pattern
//! should still be drawn after them.
//!
//! # Layout
//!
//! A 512×160 block, centred in the framebuffer, in three bands from the top:
//!
//! 1. **Patches** (64 rows): four 128-pixel squares of linear 0.0, 0.2158,
//!    1.0 and 2.0. On an 8-bit surface they read 0, 128, 255 and 255. The
//!    second is the check: 55 means the present didn't encode, and 188 means
//!    it encoded twice. The fourth checks that values above 1.0 are clamped.
//! 2. **Grey ramp** (48 rows): 16 steps of 32 pixels, evenly spaced in
//!    encoded value (0, 17, 34, … 255). Correctly encoded, each step reads
//!    its value, and the steps look evenly spaced.
//! 3. **Dark gradient** (48 rows): encoded values from 0 to 64/255, smoothly
//!    across the band, so each 8-bit code covers about 8 columns. Without
//!    the encode, the band only reaches code 13, in wide steps with the darks
//!    crushed.

use geeb::{CartCtx, wgpu};

/// The pattern's width in texels.
const WIDTH: u32 = 512;

/// The rows of each band, from the top.
const PATCH_ROWS: u32 = 64;
const RAMP_ROWS: u32 = 48;
const GRADIENT_ROWS: u32 = 48;

/// The pattern's height in texels.
const HEIGHT: u32 = PATCH_ROWS + RAMP_ROWS + GRADIENT_ROWS;

/// Bytes per texel: four `f16` channels.
const TEXEL_BYTES: u32 = 8;

/// The `f16` bits of 1.0.
const ONE: u16 = 0x3C00;

/// The `f16` bits of the linear value that 8-bit sRGB encodes as 128.
///
/// 128/255 decodes to 0.2158605 exactly. The nearest `f16` is 0x32E8,
/// 0.2158203, which encodes to 127.99, well clear of the rounding boundary
/// at 127.5.
const MID_GREY: u16 = 0x32E8;

/// The patches' values, left to right: 0.0, the mid grey, 1.0 and 2.0.
const PATCHES: [u16; 4] = [0x0000, MID_GREY, ONE, 0x4000];

/// The test pattern's texture, uploaded once.
pub(crate) struct Pattern {
    /// The pattern, in the framebuffer's format so it can be copied in.
    texture: wgpu::Texture,
}

impl Pattern {
    /// Creates the pattern's texture and uploads the pattern into it.
    pub(crate) fn new(ctx: &CartCtx<'_>) -> Self {
        let size = wgpu::Extent3d { width: WIDTH, height: HEIGHT, depth_or_array_layers: 1 };

        // A texture copy needs both textures in the same format, so this
        // matches the framebuffer's.
        let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("diagnostics test pattern"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        ctx.queue().write_texture(
            texture.as_image_copy(),
            &texels(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * TEXEL_BYTES),
                rows_per_image: None,
            },
            size,
        );

        log::info!(
            "pattern: patches read 0, 128, 255, 255 (128 reading 55: not encoded; 188: encoded twice); \
             ramp steps of 17; dark gradient codes 0 to 64, about 8 columns each"
        );

        Self { texture }
    }

    /// Copies the pattern into the centre of the framebuffer.
    ///
    /// The framebuffer must be at least as large as the pattern.
    pub(crate) fn copy_to(&self, ctx: &mut CartCtx<'_>) {
        let framebuffer = ctx.framebuffer().texture();
        let origin = wgpu::Origin3d {
            x: (framebuffer.width() - WIDTH) / 2,
            y: (framebuffer.height() - HEIGHT) / 2,
            z: 0,
        };
        ctx.encoder().copy_texture_to_texture(
            self.texture.as_image_copy(),
            wgpu::TexelCopyTextureInfo {
                texture: framebuffer,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            self.texture.size(),
        );
    }
}

/// Builds the pattern's texels, row by row, as little-endian `f16` RGBA.
fn texels() -> Vec<u8> {
    let mut bytes = Vec::with_capacity((WIDTH * HEIGHT * TEXEL_BYTES) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let grey = if y < PATCH_ROWS {
                PATCHES[(x / (WIDTH / 4)) as usize]
            } else if y < PATCH_ROWS + RAMP_ROWS {
                // 16 steps, evenly spaced in encoded value.
                let step = x / (WIDTH / 16);
                f16_bits(srgb_to_linear(step as f32 * 17.0 / 255.0))
            } else {
                // Encoded 0 to 64/255, eight columns per 8-bit code.
                f16_bits(srgb_to_linear(x as f32 / 8.0 / 255.0))
            };
            for channel in [grey, grey, grey, ONE] {
                bytes.extend_from_slice(&channel.to_le_bytes());
            }
        }
    }
    bytes
}

/// Decodes an sRGB-encoded value in [0, 1] to linear light.
fn srgb_to_linear(encoded: f32) -> f32 {
    if encoded <= 0.040_45 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a non-negative, finite `f32` below 65504 to `f16` bits, rounding
/// to nearest, ties to even.
fn f16_bits(value: f32) -> u16 {
    debug_assert!((0.0..65_504.0).contains(&value), "{value} is outside the range f16_bits handles");

    let bits = value.to_bits();
    let exponent = ((bits >> 23) & 0xff) as i32 - 127;

    // Below the smallest normal `f16`, 2^-14, `f16` counts in steps of
    // 2^-24. Scaling by a power of two is exact, so this rounds only once. A
    // value that rounds up to 1024 steps becomes the smallest normal, which
    // has the same bits. Zero lands here too.
    if exponent < -14 {
        return (value * 2.0_f32.powi(24)).round_ties_even() as u16;
    }

    let mantissa = bits & 0x7f_ffff;
    let half = (((exponent + 15) as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1fff;

    // A carry out of the mantissa moves into the exponent, which is the
    // correctly rounded result.
    let round_up = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    (half + u32::from(round_up)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mid_grey_is_the_nearest_f16() {
        assert_eq!(f16_bits(srgb_to_linear(128.0 / 255.0)), MID_GREY);
    }

    #[test]
    fn f16_bits_matches_known_values() {
        assert_eq!(f16_bits(0.0), 0x0000);
        assert_eq!(f16_bits(1.0), ONE);
        assert_eq!(f16_bits(2.0), 0x4000);
        assert_eq!(f16_bits(2.0_f32.powi(-24)), 0x0001);
        assert_eq!(f16_bits(2.0_f32.powi(-14)), 0x0400);
        // Ties round to even: down from an even mantissa, up from an odd one.
        assert_eq!(f16_bits(1.0 + 2.0_f32.powi(-11)), 0x3C00);
        assert_eq!(f16_bits(1.0 + 3.0 * 2.0_f32.powi(-11)), 0x3C02);
    }
}
