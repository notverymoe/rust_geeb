//! Frame capture: the framebuffer, or what the present makes of it, drawn
//! into an sRGB texture and read back from the GPU.
//!
//! Both targets go through the present's own shader and bind group, so a
//! capture encodes exactly as the present does. The surface itself is never
//! read: surfaces don't guarantee `COPY_SRC`, and canvases on web offer no
//! sRGB format. The present pass is drawn again into a texture of the
//! surface's size instead.

use std::sync::{Arc, OnceLock};

use super::{PresentEncoding, PresentTarget, Presenter, calculate_viewport, pipeline::PresentPipeline};
use crate::context::aspect_clamp_max_dim;

/// The capture texture's format: sRGB, so the hardware clamps and encodes
/// on write, as the present does on an sRGB surface. It's the same on every
/// platform, since only canvases lack sRGB formats, not textures.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The present target a capture is drawn for.
const TARGET: PresentTarget = PresentTarget { format: FORMAT, encoding: PresentEncoding::HardwareSrgb };

/// What a capture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    /// The framebuffer the cart draws into, at its own size.
    Framebuffer,

    /// The surface as presented: the framebuffer scaled and letterboxed at
    /// the surface's size.
    Surface,
}

/// A capture's pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureImage {
    /// The width in pixels.
    pub width: u32,

    /// The height in pixels.
    pub height: u32,

    /// sRGB-encoded RGBA, 8 bits a channel, rows top to bottom with no
    /// padding. Alpha is always opaque.
    pub pixels: Vec<u8>,
}

/// A capture on its way back from the GPU.
///
/// The buffer maps once the submit that recorded it is done. Check
/// [`is_done`](Self::is_done) on later runs, then [`finish`](Self::finish)
/// it. Natively, wgpu completes the map while processing a later submit, or
/// a device poll.
#[derive(Debug)]
pub struct CaptureReadback {
    /// The pixels, each row padded to `padded_row` bytes.
    buffer: wgpu::Buffer,

    /// The image's width in pixels.
    width: u32,

    /// The image's height in pixels.
    height: u32,

    /// Bytes per row in the buffer: a row's pixels, rounded up to wgpu's
    /// copy alignment.
    padded_row: u32,

    /// Set once the map completes: `Ok` if it succeeded, or the error.
    mapped: Arc<OnceLock<Result<(), String>>>,
}

impl CaptureReadback {
    /// Returns whether the map has completed, successfully or not.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.mapped.get().is_some()
    }

    /// Reads the pixels once the map has completed, dropping the rows'
    /// padding.
    ///
    /// # Errors
    ///
    /// Returns the error if the map failed, hasn't completed yet, or its
    /// range can't be read.
    pub fn finish(self) -> Result<CaptureImage, String> {
        match self.mapped.get() {
            None => return Err("the capture hasn't come back from the GPU yet".to_owned()),
            Some(Err(error)) => return Err(format!("the capture couldn't be read back: {error}")),
            Some(Ok(())) => {}
        }
        let (row, _) = row_bytes(self.width);
        let pixels = self
            .buffer
            .get_mapped_range(..)
            .map(|data| unpad_rows(&data, self.padded_row as usize, row as usize))
            .map_err(|error| format!("the capture's buffer couldn't be read: {error}"));
        self.buffer.unmap();
        Ok(CaptureImage { width: self.width, height: self.height, pixels: pixels? })
    }
}

impl Presenter {
    /// Records a capture of `target` into `encoder`, and returns its
    /// readback, which maps once the encoder's submit is done.
    ///
    /// The framebuffer is captured as it stands when the encoder runs, so
    /// record this after the work it should show. `surface` is the surface's
    /// size in physical pixels, used for [`CaptureTarget::Surface`]; a zero
    /// side counts as 1, and one over the device's limit is brought down as
    /// the surface's own size is.
    #[expect(clippy::missing_panics_doc, reason = "update_binding always leaves a binding, so it can't panic")]
    pub fn record_capture(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: CaptureTarget,
        surface: (u32, u32),
    ) -> CaptureReadback {
        self.update_binding(device);
        let capture = self
            .capture_pipeline
            .get_or_insert_with(|| PresentPipeline::new(device, &self.shader, &self.pipeline_layout, TARGET));
        let binding = self.binding.as_ref().expect("update_binding always leaves a binding");

        let framebuffer = self.framebuffer.texture();
        let (width, height) = match target {
            CaptureTarget::Framebuffer => (framebuffer.width(), framebuffer.height()),
            CaptureTarget::Surface => surface_size(surface, device.limits().max_texture_dimension_2d),
        };
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("GEEB capture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        // The viewport is the present's, so the surface target letterboxes
        // as the present does, and the framebuffer target fills its texture.
        let (vp_x, vp_y, vp_w, vp_h) = calculate_viewport(
            width as f32,
            height as f32,
            framebuffer.width() as f32,
            framebuffer.height() as f32,
            self.sizing.is_integer_scaled(),
        );
        {
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("GEEB capture pass"),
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
            pass.set_viewport(vp_x, vp_y, vp_w, vp_h, 0.0, 1.0);
            pass.set_pipeline(&capture.pipeline);
            pass.set_bind_group(0, &binding.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        // A texture-to-buffer copy's rows start on 256-byte boundaries, so
        // each row is padded, and `finish` drops the padding.
        let (_, padded_row) = row_bytes(width);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("GEEB capture readback"),
            size: u64::from(padded_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: None,
                },
            },
            size,
        );

        let mapped = Arc::new(OnceLock::new());
        let on_mapped = Arc::clone(&mapped);
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Read, .., move |result| {
            let _ = on_mapped.set(result.map_err(|error| error.to_string()));
        });

        CaptureReadback { buffer, width, height, padded_row, mapped }
    }
}

/// Returns the size a surface of `width` × `height` physical pixels is
/// configured at, on a device whose `max_texture_dimension_2d` is `limit`.
fn surface_size((width, height): (u32, u32), limit: u32) -> (u32, u32) {
    aspect_clamp_max_dim(limit.into(), width.into(), height.into())
}

/// Returns the length in bytes of a row of `width` pixels, and that length
/// padded to wgpu's copy alignment, as the row sits in the readback buffer.
const fn row_bytes(width: u32) -> (u32, u32) {
    let row = width * 4;
    (row, row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT))
}

/// Returns `padded`'s rows, each `padded_row` bytes long in it, cut back to
/// their first `row` bytes.
fn unpad_rows(padded: &[u8], padded_row: usize, row: usize) -> Vec<u8> {
    padded.chunks(padded_row).flat_map(|padded| &padded[..row]).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::{row_bytes, surface_size, unpad_rows};

    /// A window across several monitors can be larger than any texture.
    #[test]
    fn a_surface_past_the_limit_is_captured_at_the_size_its_configured_at() {
        assert_eq!(surface_size((2560, 1440), 8192), (2560, 1440));
        assert_eq!(surface_size((11520, 2160), 8192), (8192, 1536));
        assert_eq!(surface_size((0, 0), 8192), (1, 1));
    }

    #[test]
    fn a_row_is_four_bytes_a_pixel_padded_to_256() {
        assert_eq!(row_bytes(1), (4, 256));
        assert_eq!(row_bytes(3), (12, 256));
        assert_eq!(row_bytes(64), (256, 256));
        assert_eq!(row_bytes(65), (260, 512));
    }

    #[test]
    fn padded_rows_are_cut_back_to_their_pixels() {
        // Three pixels a row, 12 bytes, isn't a multiple of 256, so each row
        // is padded to 256 in the buffer.
        let height = 2;
        let (row, padded_row) = row_bytes(3);
        let (row, padded_row) = (row as usize, padded_row as usize);

        let mut padded = vec![0xAA; padded_row * height];
        let mut expected = Vec::new();
        for y in 0..height {
            for x in 0..row {
                let byte = (y * row + x) as u8;
                padded[y * padded_row + x] = byte;
                expected.push(byte);
            }
        }

        assert_eq!(unpad_rows(&padded, padded_row, row), expected);
    }

    #[test]
    fn rows_that_fill_the_alignment_are_kept_whole() {
        let padded: Vec<u8> = (0..=255).cycle().take(512).collect();
        assert_eq!(unpad_rows(&padded, 256, 256), padded);
    }
}
