//! The presentation test pattern: known linear values in the framebuffer, for
//! checking the present's sRGB encoding and scaling in a screenshot.
//!
//! The pattern is uploaded once in init, as textures in the framebuffer's
//! own format, and copied into the framebuffer after each clear. Copying
//! rather than drawing keeps sampling out of the check, so the framebuffer
//! holds exactly the uploaded bits. Uploading only once also checks that GPU
//! resources survive the script's `destroy` and `create` steps: the pattern
//! should still be drawn after them.
//!
//! # Border
//!
//! A one-pixel white border around the framebuffer's edge. At an integer
//! scale, each side should be exactly one scale step wide, all four sides
//! the same width, and fully inside the letterbox: a side that's missing,
//! thinner or wider than the others means the viewport is cropped or isn't
//! on whole pixels. In the bilinear fallback, the border blurs into the step's
//! colour, but should still reach all four edges.
//!
//! # Checkerboards
//!
//! Two 64×32 one-texel checkerboards of black and white (linear 0.0 and 1.0),
//! inset 4 pixels from the top-left and bottom-right corners, in the same
//! phase as each other. Each has a one-texel mid-grey frame: against the
//! dark step colour, the outer black squares merge into the background, and
//! the edge squares look uneven when they aren't. The grey contrasts with
//! both square colours, so every edge square reads at its true size. At an
//! integer scale, every square should be exactly
//! one scale step across: squares of mixed widths mean texels are landing
//! unevenly, which the border alone only shows at the edges. Having one at
//! each end shows whether the error is in the offset (both wrong) or
//! accumulates across the image (only the far one wrong).
//!
//! In the bilinear fallback at exactly half size (a 320×180 surface), each
//! pixel's sample sits midway between four texels, so every pixel should
//! read 188, the encoding of linear 0.5, because the present filters in
//! linear light before it encodes. The outermost ones are darker, since they
//! blend with the grey frame. A uniform 128 would mean the blend happened on
//! encoded values. Just under full size there's barely any
//! blending, and the squares stay close to black and white.
//!
//! # Encoding block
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

/// The checkerboards' size in texels: a 64×32 board inside a one-texel
/// frame. Both are even, so the two copies share a phase whenever the
/// framebuffer's size is even too.
const CHECKER_WIDTH: u32 = 66;
const CHECKER_HEIGHT: u32 = 34;

/// How far each checkerboard sits from its corner of the framebuffer, clear
/// of the border.
const CHECKER_INSET: u32 = 4;

/// The test pattern's textures, uploaded once, each in the framebuffer's
/// format so it can be copied in.
pub(crate) struct Pattern {
    /// The encoding block.
    texture: wgpu::Texture,

    /// The checkerboard, copied into two corners.
    checker: wgpu::Texture,

    /// A white strip one texel tall, copied onto the framebuffer's top and
    /// bottom rows.
    border_row: wgpu::Texture,

    /// A white strip one texel wide, copied onto the framebuffer's left and
    /// right columns.
    border_column: wgpu::Texture,
}

impl Pattern {
    /// Creates the pattern's textures and uploads the pattern into them.
    pub(crate) fn new(ctx: &CartCtx<'_>) -> Self {
        // The strips are as long as the device allows, so they cover the
        // framebuffer at any size it's reconfigured to, and each copy takes
        // only as much as the framebuffer needs.
        let length = ctx.device().limits().max_texture_dimension_2d;
        let mut white = Vec::with_capacity((length * TEXEL_BYTES) as usize);
        for _ in 0..length {
            push_grey(&mut white, ONE);
        }
        let border_row = upload(ctx, "diagnostics border row", length, 1, &white);
        let border_column = upload(ctx, "diagnostics border column", 1, length, &white);

        let mut squares = Vec::with_capacity((CHECKER_WIDTH * CHECKER_HEIGHT * TEXEL_BYTES) as usize);
        for y in 0..CHECKER_HEIGHT {
            for x in 0..CHECKER_WIDTH {
                let frame = x == 0 || y == 0 || x == CHECKER_WIDTH - 1 || y == CHECKER_HEIGHT - 1;
                let grey = if frame {
                    MID_GREY
                } else if (x + y) % 2 == 0 {
                    ONE
                } else {
                    0x0000
                };
                push_grey(&mut squares, grey);
            }
        }
        let checker = upload(ctx, "diagnostics checkerboard", CHECKER_WIDTH, CHECKER_HEIGHT, &squares);

        let texture = upload(ctx, "diagnostics test pattern", WIDTH, HEIGHT, &texels());

        log::info!(
            "pattern: patches read 0, 128, 255, 255 (128 reading 55: not encoded; 188: encoded twice); \
             ramp steps of 17; dark gradient codes 0 to 64, about 8 columns each; \
             white border one scale step wide on all four sides; \
             checkerboard squares one scale step each, 188 inside the outer ring at 320x180"
        );

        Self { texture, checker, border_row, border_column }
    }

    /// Copies the encoding block into the centre of the framebuffer, the
    /// checkerboards into two corners, and the border around its edge.
    ///
    /// The framebuffer must be at least as large as the encoding block.
    pub(crate) fn copy_to(&self, ctx: &mut CartCtx<'_>) {
        let framebuffer = ctx.framebuffer().texture();
        let (width, height) = (framebuffer.width(), framebuffer.height());
        let encoder = ctx.encoder();

        let block = wgpu::Origin3d { x: (width - WIDTH) / 2, y: (height - HEIGHT) / 2, z: 0 };
        copy(encoder, &self.texture, framebuffer, block, self.texture.size());

        let corners = [
            (CHECKER_INSET, CHECKER_INSET),
            (width - CHECKER_INSET - CHECKER_WIDTH, height - CHECKER_INSET - CHECKER_HEIGHT),
        ];
        for (x, y) in corners {
            copy(encoder, &self.checker, framebuffer, wgpu::Origin3d { x, y, z: 0 }, self.checker.size());
        }

        // The corners are written twice, by a row and a column, with the
        // same value.
        let row = wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 };
        let column = wgpu::Extent3d { width: 1, height, depth_or_array_layers: 1 };
        for y in [0, height - 1] {
            copy(encoder, &self.border_row, framebuffer, wgpu::Origin3d { x: 0, y, z: 0 }, row);
        }
        for x in [0, width - 1] {
            copy(encoder, &self.border_column, framebuffer, wgpu::Origin3d { x, y: 0, z: 0 }, column);
        }
    }
}

/// Creates a texture in the framebuffer's format, and uploads `bytes` into
/// it: little-endian `f16` RGBA, row by row.
///
/// A texture copy needs both textures in the same format, so every pattern
/// texture matches the framebuffer's.
fn upload(ctx: &CartCtx<'_>, label: &str, width: u32, height: u32, bytes: &[u8]) -> wgpu::Texture {
    let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
    let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    ctx.queue().write_texture(
        texture.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * TEXEL_BYTES), rows_per_image: None },
        size,
    );
    texture
}

/// Copies `size` texels from the top-left of `source` into `framebuffer`
/// at `origin`.
fn copy(
    encoder: &mut wgpu::CommandEncoder,
    source: &wgpu::Texture,
    framebuffer: &wgpu::Texture,
    origin: wgpu::Origin3d,
    size: wgpu::Extent3d,
) {
    encoder.copy_texture_to_texture(
        source.as_image_copy(),
        wgpu::TexelCopyTextureInfo { texture: framebuffer, mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
        size,
    );
}

/// Appends one opaque grey texel, as little-endian `f16` RGBA, with `grey`
/// in each colour channel.
fn push_grey(bytes: &mut Vec<u8>, grey: u16) {
    for channel in [grey, grey, grey, ONE] {
        bytes.extend_from_slice(&channel.to_le_bytes());
    }
}

/// Builds the encoding block's texels, row by row, as little-endian `f16`
/// RGBA.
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
            push_grey(&mut bytes, grey);
        }
    }
    bytes
}

/// Decodes an sRGB-encoded value in [0, 1] to linear light.
fn srgb_to_linear(encoded: f32) -> f32 {
    if encoded <= 0.040_45 { encoded / 12.92 } else { ((encoded + 0.055) / 1.055).powf(2.4) }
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
