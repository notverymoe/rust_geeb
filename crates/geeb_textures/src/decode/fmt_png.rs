//! Decodes PNG files a row at a time.
//!
//! An interlaced file is seven smaller images, or passes, each with some of the pixels spread evenly over the whole.
//! Every pass's rows are placed as they come, so there's no full image to put together first.

use std::io::{BufRead, Seek};

use geeb_core_jobs::yield_if_due;

use crate::{
    error::ImageError,
    load::Format,
    probe::{ChannelOrder, Channels},
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// The passes of an interlaced file, in order. Each has the column and row it starts at, then the columns and rows
/// between its pixels.
const PATTERN: [((usize, usize), (usize, usize)); 7] = [
    ((0, 0), (8, 8)),
    ((4, 0), (8, 8)),
    ((0, 4), (4, 8)),
    ((2, 0), (4, 4)),
    ((0, 2), (2, 4)),
    ((1, 0), (2, 2)),
    ((0, 1), (1, 2)),
];

/// The most bytes an image's pixels can come to, at 8 or 16 bits per channel.
///
/// `png` refuses any image that's more than an allocation can hold, even to be read a row at a time, and this is what
/// that is on web. It's the same everywhere, so that a file which loads natively does on web too.
const MAX_BYTES: usize = i32::MAX as usize;

/// Decodes a file into the texture.
pub(crate) async fn decode<R: BufRead + Seek>(
    dst: &mut [u8],
    src: R,
    format: Format,
    placement: Placement,
    index: u8,
) -> Result<(), ImageError> {
    let (mut reader, mut converter, writer) = prepare_pipeline(src, format, index)?;

    let width = reader.info().width as usize;
    let height = reader.info().height as usize;

    let pattern = if reader.info().interlaced { PATTERN.as_slice() } else { [((0, 0), (1, 1))].as_slice() };

    for (pass, (offset, spacing)) in pattern.iter().enumerate() {
        // The passes before the last each cover the whole image, so all of their rows are in the way of the next.
        let is_last = pass + 1 == pattern.len();
        let count =
            (width.saturating_sub(offset.0).div_ceil(spacing.0), height.saturating_sub(offset.1).div_ceil(spacing.1));

        if count.0 == 0 {
            continue;
        }

        for row in 0..count.1 {
            if is_last && offset.1 + row * spacing.1 >= placement.rows() {
                break;
            }
            let pixels = reader
                .next_row()
                .map_err(|e| ImageError::malformed(e.to_string()))?
                .ok_or_else(|| ImageError::malformed("expected more row data"))?;
            let pixels = converter.convert(pixels.data());

            let line = Line { row: offset.1 + row * spacing.1, first_column: offset.0, spacing: spacing.0 };

            writer.write_line(dst, &placement, line, pixels);
            yield_if_due().await;
        }
    }

    Ok(())
}

/// Reads up to the pixels, and returns the reader with the two steps its rows go through.
fn prepare_pipeline<R: BufRead + Seek>(
    src: R,
    format: Format,
    index: u8,
) -> Result<(png::Reader<R>, RowConverter, PixelWriter), ImageError> {
    let mut decoder_opts = png::DecodeOptions::default();
    decoder_opts.set_ignore_iccp_chunk(true);
    decoder_opts.set_ignore_text_chunk(true);
    let mut decoder = png::Decoder::new_with_options(src, decoder_opts);
    decoder.set_transformations(png::Transformations::EXPAND);

    // Only an image that's cut up, or one with the limits raised, gets this far and is too large.
    let too_large = || ImageError::unsupported("its pixels come to more than 2 GiB, which is the most a PNG's can");
    let reader = decoder.read_info().map_err(|error| match error {
        png::DecodingError::LimitsExceeded => too_large(),
        error => ImageError::malformed(error.to_string()),
    })?;
    // `png` checks before it has read `tRNS`, so it misses the alpha that adds, on web too.
    if reader.output_buffer_size().is_none_or(|bytes| bytes > MAX_BYTES) {
        return Err(too_large());
    }
    let (decoder_color_type, decoder_bit_depth) = reader.output_color_type();

    let converter = RowConverter::new(
        match decoder_bit_depth {
            png::BitDepth::One => unreachable!(),
            png::BitDepth::Two => unreachable!(),
            png::BitDepth::Four => unreachable!(),
            png::BitDepth::Eight => Samples::U8,
            png::BitDepth::Sixteen => Samples::U16Be,
        },
        format,
    );

    let writer = PixelWriter::new(
        format,
        index,
        match decoder_color_type {
            png::ColorType::Indexed => unreachable!(),
            png::ColorType::Grayscale => Channels::Grey,
            png::ColorType::GrayscaleAlpha => Channels::GreyAlpha,
            png::ColorType::Rgb => Channels::Rgb,
            png::ColorType::Rgba => Channels::Rgba,
        },
        ChannelOrder::Rgb,
    );

    Ok((reader, converter, writer))
}

#[cfg(test)]
mod tests {
    use std::{io::Cursor, pin::pin};

    use geeb_core_files::poll_once;
    use half::f16;

    use super::*;
    use crate::{
        load::{TexMapR, TexMapRgba},
        probe::Orientation,
    };

    const R8: Format = Format::R8Unorm(TexMapR::R);

    #[test]
    fn an_image_has_the_same_most_bytes_on_every_platform() {
        use png::{BitDepth, ColorType};

        // The bytes are a pixel's once it's unpacked: at least 8 bits a channel, a palette's colours rather than its
        // indices, and an alpha channel if there's a transparent colour.
        for (color, depth, has_trns, pixel_bytes) in [
            (ColorType::Grayscale, BitDepth::One, false, 1),
            (ColorType::Grayscale, BitDepth::Eight, false, 1),
            (ColorType::Grayscale, BitDepth::Eight, true, 2),
            (ColorType::Grayscale, BitDepth::Sixteen, false, 2),
            (ColorType::Grayscale, BitDepth::Sixteen, true, 4),
            (ColorType::GrayscaleAlpha, BitDepth::Eight, false, 2),
            (ColorType::GrayscaleAlpha, BitDepth::Sixteen, false, 4),
            (ColorType::Indexed, BitDepth::One, false, 3),
            (ColorType::Indexed, BitDepth::Eight, false, 3),
            (ColorType::Indexed, BitDepth::Eight, true, 4),
            (ColorType::Rgb, BitDepth::Eight, false, 3),
            (ColorType::Rgb, BitDepth::Eight, true, 4),
            (ColorType::Rgb, BitDepth::Sixteen, false, 6),
            (ColorType::Rgb, BitDepth::Sixteen, true, 8),
            (ColorType::Rgba, BitDepth::Eight, false, 4),
            (ColorType::Rgba, BitDepth::Sixteen, false, 8),
        ] {
            let error = |side| {
                let mut file = Vec::new();
                let mut encoder = png::Encoder::new(&mut file, side, side);
                encoder.set_color(color);
                encoder.set_depth(depth);
                if color == ColorType::Indexed {
                    encoder.set_palette(vec![0; 6]);
                }
                if has_trns {
                    // An alpha for each colour of a palette, and otherwise a colour of 16-bit samples.
                    encoder.set_trns(vec![0; 2 * color.samples()]);
                }
                let mut writer = encoder.write_header().expect("the settings are valid");
                writer.write_chunk(png::chunk::IDAT, &[]).expect("the chunk is written");
                drop(writer);
                prepare_pipeline(Cursor::new(file), Format::R16Float(TexMapR::R), 0).err()
            };
            let largest = (i32::MAX as u32 / pixel_bytes).isqrt();
            let context = format!("{color:?} at {depth:?}, transparent colour: {has_trns}, {largest} a side");
            assert!(error(largest).is_none(), "{context}");
            assert!(matches!(error(largest + 1), Some(ImageError::Unsupported(_))), "{context}");
        }
    }

    /// Decodes a flat, upright file of this size.
    fn decoded(file: &[u8], format: Format, size: [u32; 2]) -> Result<Vec<u8>, ImageError> {
        let mut texture = vec![0; (size[0] * size[1] * format.pixel_bytes()) as usize];
        let placement = Placement::new(Orientation::Upright, size, size, 1, format.pixel_bytes());
        {
            let mut decode = pin!(decode(&mut texture, Cursor::new(file), format, placement, 0));
            // It yields whenever its time is up.
            loop {
                if let Some(result) = poll_once(decode.as_mut()) {
                    break result?;
                }
            }
        }
        Ok(texture)
    }

    /// Returns a file with these rows of packed pixels.
    fn file(size: [u32; 2], color: png::ColorType, depth: png::BitDepth, rows: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, size[0], size[1]);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == png::ColorType::Indexed {
            encoder.set_palette(vec![10, 20, 30, 40, 50, 60]);
        }
        let mut writer = encoder.write_header().expect("the settings are valid");
        writer.write_image_data(rows).expect("the pixels fit");
        writer.finish().expect("the file is written");
        file
    }

    /// Returns an interlaced 8-bit grey file, which `png` can't write. Each pixel is 16 times its row plus its column.
    fn interlaced([width, height]: [u32; 2]) -> Vec<u8> {
        // The rows of each pass, with the byte before each that says it isn't filtered.
        let mut rows = Vec::new();
        for (first_column, column_step, first_row, row_step) in
            [(0, 8, 0, 8), (4, 8, 0, 8), (0, 4, 4, 8), (2, 4, 0, 4), (0, 2, 2, 4), (1, 2, 0, 2), (0, 1, 1, 2)]
        {
            for row in (first_row..height).step_by(row_step).filter(|_| first_column < width) {
                rows.push(0);
                rows.extend((first_column..width).step_by(column_step).map(|column| (row * 16 + column) as u8));
            }
        }

        // One uncompressed block. Its checksum is left as 0, since `png` skips it by default.
        let length = rows.len() as u16;
        let mut pixels = vec![0x78, 0x01, 0x01];
        pixels.extend(length.to_le_bytes().into_iter().chain((!length).to_le_bytes()).chain(rows).chain([0; 4]));

        let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
        header.extend([8, 0, 0, 0, 1]);

        let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [(b"IHDR", header), (b"IDAT", pixels), (b"IEND", Vec::new())] {
            let chunk = [kind.as_slice(), &data].concat();
            file.extend((data.len() as u32).to_be_bytes());
            file.extend(&chunk);
            file.extend(crc32(&chunk).to_be_bytes());
        }
        file
    }

    /// Returns the checksum a PNG chunk ends with.
    fn crc32(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xEDB8_8320 * (crc & 1)))
        })
    }

    #[test]
    fn interlaced_images_of_any_size_come_out_whole() {
        // Up to 9, so that every pass is empty in some of them.
        for width in 1..=9 {
            for height in 1..=9 {
                let size = [width, height];
                let expected: Vec<u8> =
                    (0..height).flat_map(|row| (0..width).map(move |column| (row * 16 + column) as u8)).collect();
                assert_eq!(decoded(&interlaced(size), R8, size).expect("the file is valid"), expected, "{size:?}");
            }
        }
    }

    #[test]
    fn fewer_than_8_bits_and_palettes_are_expanded() {
        // The pixels 1, 0, 1 in the top bits of a byte.
        let bits = file([3, 1], png::ColorType::Grayscale, png::BitDepth::One, &[0b1010_0000]);
        assert_eq!(decoded(&bits, R8, [3, 1]).expect("the file is valid"), [255, 0, 255]);

        let palette = file([3, 1], png::ColorType::Indexed, png::BitDepth::One, &[0b1010_0000]);
        let rgba = decoded(&palette, Format::Rgba8Unorm(TexMapRgba::RGBA), [3, 1]).expect("the file is valid");
        assert_eq!(rgba, [40, 50, 60, 255, 10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn sixteen_bits_become_floats() {
        let deep = file([2, 1], png::ColorType::Grayscale, png::BitDepth::Sixteen, &[0x80, 0, 0xFF, 0xFF]);
        let halves = decoded(&deep, Format::R16Float(TexMapR::R), [2, 1]).expect("the file is valid");
        let expected = [f16::from_f32(32768.0 / 65535.0), f16::ONE].map(f16::to_le_bytes).concat();
        assert_eq!(halves, expected);
    }

    #[test]
    fn the_first_few_tiles_do_not_need_the_rows_after_them() {
        // Two 8 by 8 tiles over each other, of which the first is taken.
        let first = |file: &[u8], orientation| {
            let mut texture = vec![0; 8 * 8];
            let placement = Placement::new(orientation, [8, 16], [8, 8], 1, 1);
            {
                let mut decode = pin!(decode(&mut texture, Cursor::new(file), R8, placement, 0));
                while poll_once(decode.as_mut()).map(|result| result.expect("the file is valid")).is_none() {}
            }
            texture
        };
        let pixels: Vec<u8> = (0..16).flat_map(|row| (0..8).map(move |column| row * 16 + column)).collect();
        let flat = file([8, 16], png::ColorType::Grayscale, png::BitDepth::Eight, &pixels);
        for file in [flat, interlaced([8, 16])] {
            assert_eq!(first(&file, Orientation::Upright), pixels[..64]);
            // Upside down, the first tile is the last one stored.
            let turned: Vec<u8> = pixels[64..].chunks(8).rev().flatten().copied().collect();
            assert_eq!(first(&file, Orientation::FlipY), turned);
        }
    }

    #[test]
    fn a_file_that_ends_early_is_an_error() {
        let pixels: Vec<u8> = (0..64 * 64_u32).map(|index| (index * index / 7) as u8).collect();
        let mut file = file([64, 64], png::ColorType::Grayscale, png::BitDepth::Eight, &pixels);
        file.truncate(file.len() / 2);
        assert!(matches!(decoded(&file, R8, [64, 64]), Err(ImageError::Malformed(_))));
    }
}
