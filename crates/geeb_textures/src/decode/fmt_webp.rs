//! Decodes WebP files. The library only gives a whole image at once, so there's nowhere to yield until it's done.

use std::io::Cursor;

use geeb_core_jobs::yield_if_due;
use image_webp::WebPDecoder;

use crate::{
    error::ImageError,
    load::Format,
    probe::{ChannelOrder, Channels, fmt_webp::image_error},
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// Decodes a still file into the texture.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    format: Format,
    placement: Placement,
    index: u8,
) -> Result<(), ImageError> {
    let mut decoder = WebPDecoder::new(Cursor::new(src)).map_err(image_error)?;
    let channels = Channels::new(false, decoder.has_alpha());
    let row_bytes = decoder.dimensions().0 as usize * channels.count() as usize;

    let size = decoder.output_buffer_size().ok_or_else(|| ImageError::unsupported("it's too large for memory"))?;
    let mut image = vec![0; size];
    decoder.read_image(&mut image).map_err(image_error)?;
    yield_if_due().await;

    let mut converter = RowConverter::new(Samples::U8, format);
    let writer = PixelWriter::new(format, index, channels, ChannelOrder::Rgb);
    for (row, pixels) in image.chunks_exact(row_bytes).take(placement.rows()).enumerate() {
        let line = Line { row, first_column: 0, spacing: 1 };
        writer.write_line(dst, &placement, line, converter.convert(pixels));
        yield_if_due().await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use geeb_core_files::poll_once;
    use image_webp::{ColorType, WebPEncoder};

    use super::*;
    use crate::{load::TexMapRgba, probe::Orientation};

    /// Decodes a flat, upright 16 by 9 file to RGBA.
    fn decoded(file: &[u8]) -> Result<Vec<u8>, ImageError> {
        let mut texture = vec![0; 16 * 9 * 4];
        let placement = Placement::new(Orientation::Upright, [16, 9], [16, 9], 1, 4);
        {
            let mut decode = pin!(decode(&mut texture, file, Format::Rgba8Unorm(TexMapRgba::RGBA), placement, 0));
            // It yields whenever its time is up.
            loop {
                if let Some(result) = poll_once(decode.as_mut()) {
                    break result?;
                }
            }
        }
        Ok(texture)
    }

    /// Returns a lossless 16 by 9 file.
    fn file(pixels: &[u8], color: ColorType) -> Vec<u8> {
        let mut file = Vec::new();
        WebPEncoder::new(&mut file).encode(pixels, 16, 9, color).expect("the image is valid");
        file
    }

    #[test]
    fn images_decode_with_and_without_alpha() {
        let rgba: Vec<u8> = (0..16 * 9_u8).flat_map(|index| [index % 16, index / 16, 9, index]).collect();
        assert_eq!(decoded(&file(&rgba, ColorType::Rgba8)).expect("the file is valid"), rgba);

        let rgb: Vec<u8> = rgba.chunks(4).flat_map(|pixel| pixel[..3].to_vec()).collect();
        let opaque: Vec<u8> = rgb.chunks(3).flat_map(|pixel| [pixel, &[255]].concat()).collect();
        assert_eq!(decoded(&file(&rgb, ColorType::Rgb8)).expect("the file is valid"), opaque);
    }

    #[test]
    fn a_file_that_ends_early_is_an_error() {
        let rgb: Vec<u8> = (0..16 * 9 * 3_u32).map(|index| (index * index / 7) as u8).collect();
        let file = file(&rgb, ColorType::Rgb8);
        assert!(matches!(decoded(&file[..file.len() / 2]), Err(ImageError::Malformed(_))));
    }
}
