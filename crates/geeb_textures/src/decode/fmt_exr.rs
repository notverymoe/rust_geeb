//! Decodes `OpenEXR` files a block at a time, which is a tile or up to 256 rows.
//!
//! A block holds its rows one after another, and each row holds each channel's samples in turn rather than pixels. So
//! a row's channels are brought together before it's converted, leaving any colour the file lacks at 0. Blocks can
//! come in any order, and each says where it goes and which mip level it's part of.

use std::io::Cursor;

use exr::{
    block::{UncompressedBlock, read, reader::ChunksReader},
    meta::attribute::SampleType as ExrSampleType,
};
use geeb_core_jobs::yield_if_due;
use half::f16;

use crate::{
    error::ImageError,
    load::{Format, TextureShape},
    probe::{
        ChannelOrder, ImageHeaderInfo,
        fmt_exr::{image_error, sample_place},
    },
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// Decodes a file, whose probe gave `header`, into the texture.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    format: Format,
    header: &ImageHeaderInfo,
    shape: TextureShape,
    index: u8,
) -> Result<(), ImageError> {
    let reader = read(Cursor::new(src), false).map_err(image_error)?;
    let layer = reader.headers().first().ok_or_else(|| ImageError::malformed("it has no header"))?;
    let channels: Vec<_> = layer
        .channels
        .list
        .iter()
        .map(|channel| (channel.sample_type, sample_place(channel, &layer.channels, header.channels)))
        .collect();

    // Where each mip level's bytes start, and its pixels go.
    let mut start = 0;
    let levels: Vec<_> = (0..shape.mip_levels)
        .map(|level| {
            let halve = |side: u32| (side >> level).max(1);
            let stored = [header.width, header.height].map(halve);
            let tile = shape.tile.map(halve);
            let placement = Placement::new(header.orientation, stored, tile, shape.size[2], format.pixel_bytes());
            let level_start = start;
            start += shape.level_bytes(level, format) as usize;
            (level_start, placement)
        })
        .collect();

    let is_half = header.pixels().bits_per_channel == 16;
    let mut converter = RowConverter::new(if is_half { Samples::F16Le } else { Samples::F32Le }, format);
    let writer = PixelWriter::new(format, index, header.channels, ChannelOrder::Rgb);
    let samples_per_pixel = header.channels.count() as usize;
    let mut row = Vec::new();

    // Only the first layer, the levels the texture takes, and the rows it needs of them. A mip level's index is the same
    // in both directions.
    let blocks = reader
        .filter_chunks(false, |_, _, block| {
            block.layer == 0
                && block.level.x() == block.level.y()
                && levels.get(block.level.x()).is_some_and(|(_, placement)| block.pixel_position.y() < placement.rows())
        })
        .map_err(image_error)?;
    for block in blocks.sequential_decompressor(false) {
        let UncompressedBlock { index: block, data } = block.map_err(image_error)?;
        // The blocks were picked by where the header puts them, and a damaged file can have another in its place.
        let level = (block.layer == 0 && block.level.x() == block.level.y()).then(|| levels.get(block.level.x()));
        let Some((level_start, placement)) = level.flatten() else {
            return Err(ImageError::malformed("one of its blocks belongs to another layer or mip level"));
        };
        let width = block.pixel_size.width();
        let mut data = &data[..];

        for y in 0..block.pixel_size.height() {
            row.clear();
            row.resize(width * samples_per_pixel * if is_half { 2 } else { 4 }, 0);
            for &(sample_type, place) in &channels {
                let (samples, rest) = data
                    .split_at_checked(width * sample_type.bytes_per_sample())
                    .ok_or_else(|| ImageError::malformed("one of its blocks is too small"))?;
                data = rest;
                if let Some(place) = place {
                    interleave(samples, sample_type, &mut row, is_half, place, samples_per_pixel);
                }
            }

            let line = Line { row: block.pixel_position.y() + y, first_column: block.pixel_position.x(), spacing: 1 };
            writer.write_line(&mut dst[*level_start..], placement, line, converter.convert(&row));
            // Not only once a block, since one can hold 256 rows.
            yield_if_due().await;
        }
    }
    Ok(())
}

/// Copies a channel's samples to its `place` in each pixel of `row`, as 32-bit floats unless the row `is_half`.
///
/// The decoder gives samples in the machine's byte order, and the row is little-endian.
fn interleave(
    samples: &[u8],
    sample_type: ExrSampleType,
    row: &mut [u8],
    is_half: bool,
    place: usize,
    samples_per_pixel: usize,
) {
    match (sample_type, is_half) {
        (ExrSampleType::F16, true) => {
            for (pixel, sample) in row.chunks_exact_mut(samples_per_pixel * 2).zip(samples.as_chunks().0) {
                pixel[place * 2..][..2].copy_from_slice(&f16::from_ne_bytes(*sample).to_le_bytes());
            }
        }
        (ExrSampleType::F16, false) => {
            for (pixel, sample) in row.chunks_exact_mut(samples_per_pixel * 4).zip(samples.as_chunks().0) {
                pixel[place * 4..][..4].copy_from_slice(&f16::from_ne_bytes(*sample).to_f32().to_le_bytes());
            }
        }
        (ExrSampleType::F32, false) => {
            for (pixel, sample) in row.chunks_exact_mut(samples_per_pixel * 4).zip(samples.as_chunks().0) {
                pixel[place * 4..][..4].copy_from_slice(&f32::from_ne_bytes(*sample).to_le_bytes());
            }
        }
        (ExrSampleType::F32, true) | (ExrSampleType::U32, _) => {
            unreachable!("the probe takes the widest type, and skips integers")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use exr::{
        image::{
            AnyChannel, AnyChannels, Blocks, Encoding as ExrEncoding, FlatSamples, Image, Levels, write::WritableImage,
        },
        math::RoundingMode,
        meta::{attribute::LineOrder, mip_map_levels},
        prelude::Compression,
    };
    use geeb_core_files::poll_once;

    use super::*;
    use crate::{
        error::TextureLoadError,
        limits::{CompressionSupport, Limits},
        load::{ImageSource, Target, TexMapRgba, TextureLoad, TextureLoadDescriptor, Tiling, load},
    };

    /// Loads a file as 32-bit floats, whichever alpha it has.
    fn loaded(file: &[u8], target: Target) -> Result<TextureLoad, TextureLoadError> {
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let format = Format::Rgba32Float(TexMapRgba::RGBA);
        let descriptor = TextureLoadDescriptor::new(limits, target, format, [ImageSource::Bytes(file)]);
        let mut load = pin!(load(None, descriptor.with_alpha_mode(None)));
        // It yields whenever its time is up.
        loop {
            if let Some(result) = poll_once(load.as_mut()) {
                return result;
            }
        }
    }

    /// Returns a load's pixels.
    fn pixels(file: &[u8], target: Target) -> Vec<[f32; 4]> {
        let texture = loaded(file, target).unwrap_or_else(|error| panic!("{target:?}: {error}"));
        let bytes = texture.data.into_bytes();
        let floats: Vec<f32> = bytes.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
        floats.as_chunks().0.to_vec()
    }

    /// Returns a file of these channels, split into blocks as `blocks` says.
    fn file(size: (usize, usize), blocks: Blocks, channels: Vec<(&str, Levels<FlatSamples>)>) -> Vec<u8> {
        let encoding = ExrEncoding { compression: Compression::ZIP16, blocks, line_order: LineOrder::Increasing };
        let channels = channels.into_iter().map(|(name, levels)| AnyChannel::new(name, levels)).collect();
        let mut file = Cursor::new(Vec::new());
        Image::from_encoded_channels(size, encoding, AnyChannels::sort(channels))
            .write()
            .non_parallel()
            .to_buffered(&mut file)
            .expect("the image is valid");
        file.into_inner()
    }

    /// Returns `count` samples that go up by 1 from `first`, as half floats.
    fn half(first: usize, count: usize) -> FlatSamples {
        FlatSamples::F16((first..first + count).map(|value| f16::from_f32(value as f32)).collect())
    }

    /// Returns `count` samples that go up by 1 from `first`, as 32-bit floats.
    fn float(first: usize, count: usize) -> FlatSamples {
        FlatSamples::F32((first..first + count).map(|value| value as f32).collect())
    }

    #[test]
    fn channels_go_to_their_places_whatever_else_there_is() {
        let of = |channels: Vec<(&str, FlatSamples)>| {
            let channels = channels.into_iter().map(|(name, samples)| (name, Levels::Singular(samples))).collect();
            pixels(&file((2, 1), Blocks::ScanLines, channels), Target::D2)
        };
        let rgba = vec![("R", half(10, 2)), ("G", half(20, 2)), ("B", half(30, 2)), ("A", half(0, 2))];
        assert_eq!(of(rgba), [[10.0, 20.0, 30.0, 0.0], [11.0, 21.0, 31.0, 1.0]]);

        // Both kinds of float, an integer channel, another layer's, and no green.
        let ids = FlatSamples::U32(vec![7, 8]);
        let mixed =
            vec![("R", half(10, 2)), ("B", float(100_000, 2)), ("A", half(0, 2)), ("ID", ids), ("Fog.G", float(5, 2))];
        assert_eq!(of(mixed), [[10.0, 0.0, 100_000.0, 0.0], [11.0, 0.0, 100_001.0, 1.0]]);

        // Luminance is grey, unless there's red as well.
        assert_eq!(of(vec![("Y", half(3, 2)), ("A", half(0, 2))]), [[3.0, 3.0, 3.0, 0.0], [4.0, 4.0, 4.0, 1.0]]);
        assert_eq!(of(vec![("Y", half(3, 2)), ("R", half(8, 2))]), [[8.0, 8.0, 8.0, 1.0], [9.0, 9.0, 9.0, 1.0]]);
    }

    #[test]
    fn blocks_of_rows_and_tiles_make_the_same_image() {
        // More rows than a block holds, and tiles that don't divide it.
        let (width, height) = (21, 40);
        let expected: Vec<_> =
            (0..width * height).map(|value| [value as f32, value as f32, value as f32, 1.0]).collect();
        for blocks in [Blocks::ScanLines, Blocks::Tiles((8, 16).into())] {
            let file = file((width, height), blocks, vec![("Y", Levels::Singular(half(0, width * height)))]);
            assert_eq!(pixels(&file, Target::D2), expected, "{blocks:?}");
        }
    }

    #[test]
    fn mip_levels_come_one_after_another_where_the_target_takes_them() {
        let size = (16, 8);
        // 16×8, 8×4, 4×2, 2×1 and 1×1, each level starting from its own thousand.
        let level_data: Vec<_> = mip_map_levels(RoundingMode::Down, size.into())
            .map(|(level, size)| float(level * 1000, size.area()))
            .collect();
        let levels = Levels::Mip { rounding_mode: RoundingMode::Down, level_data };
        let file = file(size, Blocks::Tiles((4, 4).into()), vec![("Y", levels)]);

        let reds: Vec<f32> = pixels(&file, Target::D2).into_iter().map(|pixel| pixel[0]).collect();
        let expected: Vec<f32> = [128, 32, 8, 2, 1]
            .into_iter()
            .enumerate()
            .flat_map(|(level, count)| (0..count).map(move |value| (level * 1000 + value) as f32))
            .collect();
        assert_eq!(reds, expected);

        // Cut into layers, only the full size is any use.
        let cut = pixels(&file, Target::D2Array(Tiling::tiles_of_size(8, 8)));
        assert_eq!(cut.len(), 128);
        assert_eq!((cut[0][0], cut[64][0]), (0.0, 8.0));
    }

    #[test]
    fn a_block_from_another_mip_level_is_malformed() {
        let level_data = mip_map_levels(RoundingMode::Down, (8, 8).into())
            .map(|(level, size)| float(level * 1000, size.area()))
            .collect();
        let levels = Levels::Mip { rounding_mode: RoundingMode::Down, level_data };
        let mut file = file((8, 8), Blocks::Tiles((4, 4).into()), vec![("Y", levels)]);

        // Each block starts with its tile's column and row, and its mip level twice.
        let find = |file: &[u8], bytes: &[u8]| file.windows(bytes.len()).position(|window| window == bytes);
        let position = |tile: [i32; 4]| tile.map(i32::to_le_bytes).concat();
        let entry = |start: usize| (start as u64).to_le_bytes();
        // The offsets of the first level's first block, and of the second level's.
        let first = (0..file.len()).find_map(|start| {
            let at = find(&file, &entry(start))?;
            file[start..].starts_with(&position([0, 0, 0, 0])).then_some(at)
        });
        let second = (0..file.len()).find(|&start| file[start..].starts_with(&position([0, 0, 1, 1])));
        let (first, second) = (first.expect("it's in the table"), second.expect("it has mips"));
        file[first..first + 8].copy_from_slice(&entry(second));

        // Cut into tiles, only the first level is decoded.
        let result = loaded(&file, Target::D2Array(Tiling::tiles_of_size(4, 4)));
        assert!(matches!(result, Err(TextureLoadError::Malformed { .. })));
    }

    #[test]
    fn only_the_blocks_of_the_tiles_that_are_taken_are_read() {
        let file = file((32, 64), Blocks::ScanLines, vec![("Y", Levels::Singular(float(0, 32 * 64)))]);
        let cut_short = &file[..file.len() - 100];
        let tiles = Tiling::tiles_of_size(32, 32);
        let first = pixels(cut_short, Target::D2Array(tiles.first(1)));
        let reds: Vec<f32> = first.into_iter().map(|pixel| pixel[0]).collect();
        assert_eq!(reds, (0..32 * 32).map(|value| value as f32).collect::<Vec<_>>());
        assert!(loaded(cut_short, Target::D2Array(tiles)).is_err());
    }

    #[test]
    fn a_file_that_ends_early_is_an_error() {
        let file = file((32, 32), Blocks::ScanLines, vec![("Y", Levels::Singular(float(0, 32 * 32)))]);
        let result = loaded(&file[..file.len() - 100], Target::D2);
        assert!(matches!(result, Err(TextureLoadError::Malformed { .. })));
    }
}
