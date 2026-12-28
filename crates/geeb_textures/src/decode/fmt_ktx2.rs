//! Decodes KTX2 files of plain pixels, a row at a time.
//!
//! The file and the texture both hold their mip levels largest first, and within each level its images one after
//! another: an array's layers, a cubemap's faces or a 3D texture's slices. So each image has its own place in the
//! texture, unless the file's only image is a sheet that's cut into layers.
//!
//! A level can be packed on its own, with Zstandard or zlib. It's unpacked as its rows are read, so only what the
//! packing refers back to is kept: 32 KiB for zlib, and for Zstandard as much as the file says, usually 8 MiB or less,
//! and never much more than the level. The probe counts it.

use std::io::Read;

use flate2::read::ZlibDecoder;
use geeb_core_jobs::yield_if_due;
use ktx2::{Level, Reader};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder, errors::FrameDecoderError};

use crate::{
    error::ImageError,
    load::{Format, TextureShape},
    probe::{ImageHeaderInfo, PixelEncoding, SampleType, Supercompression, fmt_ktx2::zstd_window},
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// Decodes a file, whose probe gave `header`, into the texture.
pub(crate) async fn decode(
    mut dst: &mut [u8],
    src: &[u8],
    format: Format,
    header: &ImageHeaderInfo,
    shape: TextureShape,
    index: u8,
) -> Result<(), ImageError> {
    let reader = Reader::new(src).map_err(|error| ImageError::malformed(error.to_string()))?;
    let encoding = header.pixels();

    let mut converter = RowConverter::new(samples(encoding), format);
    let writer = PixelWriter::new(format, index, header.channels, encoding.channel_order);
    let pixel_bytes = (header.channels.count() * u32::from(encoding.bits_per_channel / 8)) as usize;
    let mut row_data = vec![0; header.width as usize * pixel_bytes];

    // A file with several images has one for each layer, and one image fills however many it's cut into.
    let layers = if header.depth > 1 { 1 } else { shape.size[2] };

    for (level, file_level) in (0..shape.mip_levels).zip(reader.levels()) {
        let halve = |side: u32| (side >> level).max(1);
        let [width, height] = [header.width, header.height].map(halve);
        let row_data = &mut row_data[..width as usize * pixel_bytes];
        let mut rows = LevelReader::new(&file_level, header.supercompression)?;

        let (level_dst, rest) = dst.split_at_mut(shape.level_bytes(level, format) as usize);
        dst = rest;
        let tile = shape.tile.map(halve);
        let placement = Placement::new(header.orientation, [width, height], tile, layers, format.pixel_bytes());
        let image_bytes = [tile[0], tile[1], layers, format.pixel_bytes()].map(|part| part as usize).iter().product();
        let mut images_left = if header.mips_halve_depth { halve(header.depth) } else { header.depth };
        for image_dst in level_dst.chunks_exact_mut(image_bytes) {
            for row in 0..placement.rows() {
                rows.fill().await.map_err(|error| unreadable(level, &error))?;
                rows.read_exact(row_data).map_err(|error| unreadable(level, &error))?;
                let line = Line { row, first_column: 0, spacing: 1 };
                writer.write_line(image_dst, &placement, line, converter.convert(row_data));
                yield_if_due().await;
            }
            images_left -= 1;
        }

        // Only a level that was read to its end can be checked there.
        if images_left == 0 && placement.rows() == height as usize {
            rows.finish(level)?;
        }
    }
    Ok(())
}

/// Returns the error for a level that can't be unpacked.
pub(crate) fn unreadable(level: u32, error: &std::io::Error) -> ImageError {
    ImageError::malformed(format!("its mip level {level} can't be read: {error}"))
}

/// Reads a level's pixels or blocks.
pub(crate) enum LevelReader<'a> {
    Plain(&'a [u8]),
    Zlib(ZlibDecoder<&'a [u8]>),
    /// With the packed data it hasn't used yet.
    Zstd(Box<FrameDecoder>, &'a [u8]),
}

impl Read for LevelReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(level) => level.read(buffer),
            Self::Zlib(decoder) => decoder.read(buffer),
            Self::Zstd(decoder, packed) => {
                while decoder.can_collect() == 0 && !decoder.is_finished() {
                    unpack_block(decoder, packed)?;
                }
                decoder.read(buffer)
            }
        }
    }
}

impl<'a> LevelReader<'a> {
    /// Returns a reader of a level's pixels or blocks.
    pub(crate) fn new(level: &Level<'a>, supercompression: Option<Supercompression>) -> Result<Self, ImageError> {
        Ok(match supercompression {
            None => Self::Plain(level.data),
            Some(Supercompression::Zlib) => Self::Zlib(ZlibDecoder::new(level.data)),
            Some(Supercompression::Zstd) => {
                let (decoder, packed) = start_zstd(level.data, level.uncompressed_byte_length)
                    .map_err(|error| ImageError::malformed(error.to_string()))?;
                Self::Zstd(Box::new(decoder), packed)
            }
        })
    }

    /// Unpacks until there's something to read.
    ///
    /// Zstandard gives nothing until it has all that the frame can refer back to, which is often 8 MiB. Reading would
    /// do that in one go, so this does it first, a block of up to 128 KiB at a time.
    pub(crate) async fn fill(&mut self) -> std::io::Result<()> {
        if let Self::Zstd(decoder, packed) = self {
            while decoder.can_collect() == 0 && !decoder.is_finished() {
                unpack_block(decoder, packed)?;
                yield_if_due().await;
            }
        }
        Ok(())
    }

    /// Checks the end of a level that has all been read.
    pub(crate) fn finish(mut self, level: u32) -> Result<(), ImageError> {
        // A level that goes on is as wrong as a short one. Reading past the end is also when zlib checks its checksum.
        let extra = self.read(&mut [0]).map_err(|error| unreadable(level, &error))?;
        if extra > 0 {
            return Err(ImageError::malformed(format!("its mip level {level} holds more than its size")));
        }
        // The decoder works out Zstandard's, but leaves comparing it to its caller. Not every file has one.
        if let Self::Zstd(decoder, _) = &self
            && let Some(expected) = decoder.get_checksum_from_data()
            && decoder.get_calculated_checksum() != Some(expected)
        {
            return Err(ImageError::malformed(format!("its mip level {level} doesn't match its checksum")));
        }
        Ok(())
    }
}

/// Starts unpacking a Zstandard frame that should hold `unpacked` bytes, and returns its decoder with the data after its
/// header.
///
/// The decoder keeps everything until the frame's window is full, and the frame chooses its window, so a small file
/// could unpack into gigabytes before anything is read. But a frame can't refer back further than it's long, so its
/// window is brought down to what the level needs. One that goes on past that is then found by reading it.
fn start_zstd(frame: &[u8], unpacked: u64) -> Result<(FrameDecoder, &[u8]), FrameDecoderError> {
    let smallest = (0..=u8::MAX).find(|&window| zstd_window(window) >= unpacked).unwrap_or(u8::MAX);

    let mut decoder = FrameDecoder::new();
    // For a frame whose window is all of its data, which has no byte to bring down.
    decoder.set_max_window_size(zstd_window(smallest));
    let mut packed = frame;
    // The magic number, a byte of flags, and the window, unless the flags say there's none.
    if let Some((&[a, b, c, d, flags, window], rest)) = frame.split_first_chunk()
        && flags & 0x20 == 0
    {
        packed = rest;
        let header = [a, b, c, d, flags, window.min(smallest)];
        decoder.init(header.as_slice().chain(&mut packed))?;
    } else {
        decoder.init(&mut packed)?;
    }
    Ok((decoder, packed))
}

/// Unpacks the next block of a Zstandard frame.
fn unpack_block(decoder: &mut FrameDecoder, packed: &mut &[u8]) -> std::io::Result<()> {
    decoder.decode_blocks(packed, BlockDecodingStrategy::UptoBlocks(1)).map_err(std::io::Error::other)?;
    Ok(())
}

/// Returns the type of a file's samples, which the probe has checked is one of these.
fn samples(encoding: PixelEncoding) -> Samples {
    match (encoding.sample_type, encoding.bits_per_channel) {
        (SampleType::Uint, 8) => Samples::U8,
        (SampleType::Uint, 16) => Samples::U16Le,
        (SampleType::Float, 16) => Samples::F16Le,
        (SampleType::Float, 32) => Samples::F32Le,
        (sample_type, bits) => unreachable!("the probe rejects {bits}-bit {sample_type:?} samples"),
    }
}

#[cfg(test)]
mod tests {
    use std::{io::Write, pin::pin};

    use flate2::{Compression, write::ZlibEncoder};
    use geeb_core_files::poll_once;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    use super::*;
    use crate::{
        error::TextureLoadError,
        limits::{CompressionSupport, Limits},
        load::{ImageSource, Target, TexMapRgba, TextureLoad, TextureLoadDescriptor, Tiling, load},
        probe::fmt_ktx2::testing::{File, RGBA8},
    };

    const RGBA: Format = Format::Rgba8Unorm(TexMapRgba::RGBA);

    /// Loads a file.
    fn loaded(file: &[u8], target: Target, format: Format) -> Result<TextureLoad, TextureLoadError> {
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let descriptor = TextureLoadDescriptor::new(limits, target, format, [ImageSource::Bytes(file)]);
        let mut load = pin!(load(None, descriptor));
        // It yields whenever its time is up.
        loop {
            if let Some(result) = poll_once(load.as_mut()) {
                return result;
            }
        }
    }

    /// Returns a load's bytes.
    fn bytes(file: &[u8], target: Target, format: Format) -> Box<[u8]> {
        let texture = loaded(file, target, format).unwrap_or_else(|error| panic!("{target:?}: {error}"));
        texture.data.into_bytes()
    }

    /// Returns a level of `images` RGBA images, whose pixels each hold their column, row, image and level.
    fn level(level: u8, [width, height, images]: [u8; 3]) -> Vec<u8> {
        let pixels = (0..images).flat_map(|image| (0..height).map(move |y| (image, y)));
        pixels.flat_map(|(image, y)| (0..width).flat_map(move |x| [x, y, image, level])).collect()
    }

    /// Returns `level` packed with zlib.
    fn zlib(level: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(level).expect("a vector takes any bytes");
        encoder.finish().expect("a vector takes any bytes")
    }

    #[test]
    fn layers_and_their_mips_load_however_they_are_packed() {
        // Six 8 by 8 images, which are layers or faces.
        let levels = [level(0, [8, 8, 6]), level(1, [4, 4, 6]), level(2, [2, 2, 6]), level(3, [1, 1, 6])];
        let file = File { size: [8, 8, 0], layers: 6, levels: 4, ..RGBA8 };

        for (scheme, packed) in [
            (0, levels.clone()),
            (2, levels.each_ref().map(|level| compress_to_vec(&level[..], CompressionLevel::Fastest))),
            (3, levels.each_ref().map(|level| zlib(level))),
        ] {
            let data = File { scheme, ..file }.with_levels(&packed);
            for target in [Target::D2Array(Tiling::NONE), Target::Cubemap] {
                let texture = loaded(&data, target, RGBA).unwrap_or_else(|error| panic!("{scheme}: {error}"));
                assert_eq!((texture.size, texture.mip_levels), ([8, 8, 6], 4));
                let bytes = texture.data.into_bytes();
                assert_eq!(bytes[..], levels.concat(), "scheme {scheme}, {target:?}");
            }
        }

        // Fewer layers, which come from the start of each level.
        let first: Vec<u8> = levels.iter().flat_map(|level| level[..level.len() / 3].to_vec()).collect();
        assert_eq!(bytes(&file.with_levels(&levels), Target::D2Array(Tiling::NONE.first(2)), RGBA)[..], first);
    }

    #[test]
    fn a_volumes_slices_halve_with_each_level() {
        let levels = [level(0, [4, 4, 4]), level(1, [2, 2, 2]), level(2, [1, 1, 1])];
        let data = File { size: [4, 4, 4], levels: 3, ..RGBA8 }.with_levels(&levels);
        assert_eq!(bytes(&data, Target::D3(Tiling::NONE), RGBA)[..], levels.concat());
        // An array's layers don't, so it takes the full-size level alone.
        assert_eq!(bytes(&data, Target::D2Array(Tiling::NONE), RGBA)[..], levels[0]);
        // Every slice in one row, one after another.
        assert_eq!(bytes(&data, Target::D1, RGBA)[..], levels[0]);
    }

    #[test]
    fn a_single_image_can_be_cut_and_keeps_its_mips_whole() {
        let levels = [level(0, [8, 4, 1]), level(1, [4, 2, 1])];
        let data = File { levels: 2, ..RGBA8 }.with_levels(&levels);
        let tiles = Tiling::tiles_of_size(4, 4);
        assert_eq!(bytes(&data, Target::D2, RGBA)[..], levels.concat());
        assert_eq!(bytes(&data, Target::D2Sheet(tiles), RGBA)[..], levels.concat());

        let cut = bytes(&data, Target::D2Array(tiles), RGBA);
        assert_eq!(cut.len(), levels[0].len());
        // The first pixel of the second tile.
        assert_eq!(cut[4 * 4 * 4..][..4], [4, 0, 0, 0]);
    }

    #[test]
    fn every_image_and_level_is_turned_on_its_own() {
        // Stored bottom row first.
        let levels = [level(0, [2, 2, 2]), level(1, [1, 1, 2])];
        let key_values = &[("KTXorientation", "ru")];
        let data = File { size: [2, 2, 0], layers: 2, levels: 2, key_values, ..RGBA8 }.with_levels(&levels);
        let rows: Vec<_> = levels[0].chunks(2 * 4).collect();
        let expected = [rows[1], rows[0], rows[3], rows[2], &levels[1]].concat();
        assert_eq!(bytes(&data, Target::D2Array(Tiling::NONE), RGBA)[..], expected);
    }

    #[test]
    fn samples_and_channel_order_come_from_the_format() {
        let size = [1, 1, 0];
        // B8G8R8_UNORM.
        let bgr = File { format: 30, size, pixel_bytes: 3, ..RGBA8 }.with_levels(&[vec![1, 2, 3]]);
        assert_eq!(bytes(&bgr, Target::D2, RGBA)[..], [3, 2, 1, 255]);

        let floats = |values: [f32; 4]| values.map(f32::to_le_bytes).concat();
        let float = Format::Rgba32Float(TexMapRgba::RGBA);
        // R16G16B16A16_UNORM, the same as half floats, and R32G32B32_SFLOAT.
        let unorm = [0, u16::MAX, 0, u16::MAX].map(u16::to_le_bytes).concat();
        let data = File { format: 91, size, pixel_bytes: 8, ..RGBA8 }.with_levels(&[unorm]);
        assert_eq!(bytes(&data, Target::D2, float)[..], floats([0.0, 1.0, 0.0, 1.0]));
        let half = [0.5, -2.0, 0.0, 1.0].map(|value| half::f16::from_f32(value).to_le_bytes()).concat();
        let data = File { format: 97, size, pixel_bytes: 8, ..RGBA8 }.with_levels(&[half]);
        assert_eq!(bytes(&data, Target::D2, float)[..], floats([0.5, -2.0, 0.0, 1.0]));
        let single = [0.5_f32, 7.0, -1.0].map(f32::to_le_bytes).concat();
        let data = File { format: 106, size, pixel_bytes: 12, ..RGBA8 }.with_levels(&[single]);
        assert_eq!(bytes(&data, Target::D2, float)[..], floats([0.5, 7.0, -1.0, 1.0]));
    }

    #[test]
    fn a_packed_level_has_to_be_its_size_and_undamaged() {
        let pixels = level(0, [8, 4, 1]);
        let is_malformed = |scheme, packed: Vec<u8>| {
            let result = loaded(&File { scheme, ..RGBA8 }.with_levels(&[packed]), Target::D2, RGBA);
            matches!(result, Err(TextureLoadError::Malformed { .. }))
        };
        let short = &pixels[..pixels.len() - 1];
        let long = [&pixels[..], &[0]].concat();
        for level in [short, &long] {
            assert!(is_malformed(2, compress_to_vec(level, CompressionLevel::Fastest)), "{} bytes", level.len());
            assert!(is_malformed(3, zlib(level)), "{} bytes", level.len());
        }
        // Not packed at all, and a wrong checksum, which ends the level.
        assert!(is_malformed(2, pixels.clone()));
        let mut packed = zlib(&pixels);
        assert!(!is_malformed(3, packed.clone()));
        *packed.last_mut().expect("it isn't empty") ^= 1;
        assert!(is_malformed(3, packed));
        // Zstandard's is the last thing in the file too.
        let mut packed = compress_to_vec(&pixels[..], CompressionLevel::Fastest);
        assert!(!is_malformed(2, packed.clone()));
        *packed.last_mut().expect("it isn't empty") ^= 1;
        assert!(is_malformed(2, packed));
    }

    /// Returns a Zstandard frame of `blocks` blocks, each 128 KiB of the same byte.
    fn endless(header: &[u8], blocks: usize) -> Vec<u8> {
        // Its size, and its type, a run of one byte. It isn't the last block.
        let [low, middle, high, _] = ((128_u32 * 1024) << 3 | 1 << 1).to_le_bytes();
        let blocks = [low, middle, high, 7].repeat(blocks);
        [&[0x28, 0xB5, 0x2F, 0xFD], header, &blocks].concat()
    }

    #[test]
    fn a_zstandard_window_is_no_larger_than_its_level_needs() {
        // A window of 1 GiB, on a level of two blocks.
        let frame = endless(&[0, 20 << 3], 16);
        let (mut decoder, mut packed) = start_zstd(&frame, 256 * 1024).expect("the header is valid");
        for _ in 0..3 {
            unpack_block(&mut decoder, &mut packed).expect("the block is whole");
        }
        // The third is past the level, so it can be read, rather than waiting for a GiB.
        assert!(decoder.can_collect() > 0);
        let data = File { scheme: 2, ..RGBA8 }.with_levels(&[frame]);
        assert!(matches!(loaded(&data, Target::D2, RGBA), Err(TextureLoadError::Malformed { .. })));

        // The same window on a level that is its size, in one block that isn't packed.
        let pixels = level(0, [8, 4, 1]);
        let block = u32::try_from(pixels.len()).expect("it's small") << 3 | 1;
        let header = [0x28, 0xB5, 0x2F, 0xFD, 0, 20 << 3];
        let frame = [&header, &block.to_le_bytes()[..3], &pixels].concat();
        assert_eq!(bytes(&File { scheme: 2, ..RGBA8 }.with_levels(&[frame]), Target::D2, RGBA)[..], pixels);

        // One that's all of its data, which it says is 1 GiB.
        assert!(start_zstd(&endless(&[0xA0, 0, 0, 0, 0x40], 16), 128).is_err());
    }

    #[test]
    fn only_the_rows_of_the_tiles_that_are_taken_are_read() {
        // Two tiles over each other, with the second one's half missing.
        let pixels = level(0, [4, 8, 1]);
        let file = File { size: [4, 8, 0], scheme: 3, ..RGBA8 };
        let whole = zlib(&pixels[..pixels.len() / 2]);
        let data = file.with_levels(&[whole]);
        let tiles = Tiling::tiles_of_size(4, 4);
        assert_eq!(bytes(&data, Target::D2Array(tiles.first(1)), RGBA)[..], pixels[..pixels.len() / 2]);
        assert!(loaded(&data, Target::D2Array(tiles), RGBA).is_err());
    }
}
