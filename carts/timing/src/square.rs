//! The moving square, for judging pacing by eye.
//!
//! The square is a small texture copied into the framebuffer at its
//! position, as the diagnostic cart copies its test pattern, so no pipeline
//! is needed. It moves in whole framebuffer pixels, back and forth across
//! the framebuffer's middle, by game time. It's white, or orange for a
//! moment after a disruption starts.

use geeb::{CartCtx, time::Duration, wgpu};

use crate::SPEED;

/// The square's side, in framebuffer pixels.
const SIZE: u32 = 16;

/// Bytes per texel: four `f16` channels.
const TEXEL_BYTES: u32 = 8;

/// White, as `f16` bits: linear 1.0 in every channel.
const WHITE: [u16; 4] = [0x3C00, 0x3C00, 0x3C00, 0x3C00];

/// Orange, as `f16` bits: linear 1.0, 0.25 and 0.0, opaque.
const ORANGE: [u16; 4] = [0x3C00, 0x3400, 0x0000, 0x3C00];

/// The colour the framebuffer is cleared to each frame.
const BACKGROUND: wgpu::Color = wgpu::Color { r: 0.02, g: 0.02, b: 0.02, a: 1.0 };

/// The square's two textures, uploaded once in init, in the framebuffer's
/// format so they can be copied in.
pub(crate) struct Square {
    /// The square as it usually is.
    white: wgpu::Texture,

    /// The square just after a disruption starts.
    orange: wgpu::Texture,
}

impl Square {
    /// Creates the square's textures and uploads their colours.
    pub(crate) fn new(ctx: &CartCtx<'_>) -> Self {
        Self {
            white: upload(ctx, "timing square", WHITE),
            orange: upload(ctx, "timing square, marked", ORANGE),
        }
    }

    /// Clears the framebuffer and copies the square in at its position for
    /// `game_time`, orange if `marked`.
    ///
    /// The framebuffer must be at least as large as the square.
    pub(crate) fn draw(&self, ctx: &mut CartCtx<'_>, game_time: Duration, marked: bool) {
        let view = ctx.framebuffer();
        let framebuffer = view.texture();
        let x = position(game_time, SPEED, framebuffer.width() - SIZE);
        let y = (framebuffer.height() - SIZE) / 2;
        let encoder = ctx.encoder();

        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(BACKGROUND),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..wgpu::RenderPassDescriptor::default()
        }));

        let source = if marked { &self.orange } else { &self.white };
        encoder.copy_texture_to_texture(
            source.as_image_copy(),
            wgpu::TexelCopyTextureInfo {
                texture: framebuffer,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            source.size(),
        );
    }
}

/// Returns the square's left edge for `game_time`, moving at `speed` pixels
/// per second back and forth across `span` pixels, rounded down to a whole
/// pixel.
fn position(game_time: Duration, speed: f64, span: u32) -> u32 {
    if span == 0 {
        return 0;
    }
    let span = u64::from(span);
    let travelled = (game_time.as_secs_f64() * speed) as u64 % (2 * span);
    (if travelled < span { travelled } else { 2 * span - travelled }) as u32
}

/// Creates a square texture in the framebuffer's format, filled with one
/// colour given as `f16` bits.
fn upload(ctx: &CartCtx<'_>, label: &str, colour: [u16; 4]) -> wgpu::Texture {
    let size = wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 };
    let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });

    let texel: Vec<u8> = colour.into_iter().flat_map(u16::to_le_bytes).collect();
    ctx.queue().write_texture(
        texture.as_image_copy(),
        &texel.repeat((SIZE * SIZE) as usize),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(SIZE * TEXEL_BYTES),
            rows_per_image: None,
        },
        size,
    );
    texture
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The square goes out and back in whole pixels: at 100 pixels a second
    /// across 50, it's at 25 after a quarter of a second, at the far end
    /// after half, and back at 25 after three quarters.
    #[test]
    fn position_goes_back_and_forth() {
        let at = |ms| position(Duration::from_millis(ms), 100.0, 50);
        assert_eq!([0, 250, 500, 750, 1000].map(at), [0, 25, 50, 25, 0]);
    }
}
