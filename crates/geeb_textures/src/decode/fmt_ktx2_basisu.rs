//! Transcodes KTX2 files of Basis Universal into a compressed format the GPU takes, through `basisu`.
//!
//! The file and the texture both hold their mip levels largest first, and within each level its images one after
//! another, as layers or faces. So the texture is written from start to end.
//!
//! - **UASTC and UASTC HDR** have blocks that stand alone, so an image is done in bands of block rows, with a yield
//!   after each. `basisu` has no call for part of an image, so each band is given to it as a small KTX2 file of its own.
//!   Levels are unpacked here as the bands need them, rather than by `basisu`, which does a whole level in one go.
//! - **ETC1S** is one compressed stream for each image, where blocks are predicted from the ones before. An image is the
//!   least that can be done at once.

use std::io::Read;

use basisu::{DecodeFlags, TargetFormat, Transcoder};
use geeb_core_jobs::yield_if_due;
use ktx2::Reader;

use crate::{
    error::{ImageError, UnsupportedReason},
    load::TextureShape,
    probe::{BasisKind, Encoding, ImageHeaderInfo},
};

use super::fmt_ktx2::{LevelReader, unreadable};

/// The width and height of a Basis block in pixels.
const BLOCK_SIDE: u32 = 4;

/// How many bytes a UASTC block takes, HDR or not.
const UASTC_BLOCK_BYTES: usize = 16;

/// The most block rows in a band, which is 2 to 4 ms of work on web for an image 2048 wide.
const BAND_ROWS: u32 = 16;

/// The most blocks in a band, unless a single row has more. It gives wider images fewer rows.
const BAND_BLOCKS: u32 = 2048 / BLOCK_SIDE * BAND_ROWS;

/// Transcodes a file, whose probe gave `header`, into the texture.
///
/// `dst` is exactly the size of the texture of this `shape` in `target`, which has to be one that the file's kind of
/// Basis can be transcoded to.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    target: TargetFormat,
    header: &ImageHeaderInfo,
    shape: TextureShape,
) -> Result<(), ImageError> {
    match header.encoding {
        Encoding::Basis(BasisKind::Etc1s) => decode_etc1s(dst, src, target, shape).await,
        Encoding::Basis(BasisKind::Uastc | BasisKind::UastcHdr) => decode_uastc(dst, src, target, header, shape).await,
        Encoding::Pixels(_) => unreachable!("a compressed load rejects files of pixels"),
    }
}

/// Transcodes an ETC1S file, an image at a time.
async fn decode_etc1s(
    mut dst: &mut [u8],
    src: &[u8],
    target: TargetFormat,
    shape: TextureShape,
) -> Result<(), ImageError> {
    let transcoder = Transcoder::new(src).map_err(|error| failed(&error, "its Basis data"))?;
    // Six layers can be loaded as a cubemap, and cubemaps' faces as layers, so it's the file that says which its images
    // are. One has all of a layer's faces before the next layer's.
    let faces = transcoder.face_count().max(1);

    for level in 0..shape.mip_levels {
        let error = |error| failed(&error, format_args!("its mip level {level}"));
        let image_bytes = transcoder.output_size(level, target).map_err(error)?;
        for image in 0..shape.size[2] {
            let (image_dst, rest) = dst.split_at_mut(image_bytes);
            dst = rest;
            if image == 0 {
                // Only a level's first image can be written in place.
                transcoder.transcode_into(level, target, DecodeFlags::NONE, image_dst).map_err(error)?;
            } else {
                let (layer, face) = (image / faces, image % faces);
                let blocks = transcoder.transcode_image(level, layer, face, target, DecodeFlags::NONE);
                image_dst.copy_from_slice(&blocks.map_err(error)?);
            }
            yield_if_due().await;
        }
    }
    debug_assert!(dst.is_empty(), "the texture is larger than its images");
    Ok(())
}

/// Transcodes a UASTC file, a band of block rows at a time.
async fn decode_uastc(
    mut dst: &mut [u8],
    src: &[u8],
    target: TargetFormat,
    header: &ImageHeaderInfo,
    shape: TextureShape,
) -> Result<(), ImageError> {
    let reader = Reader::new(src).map_err(|error| ImageError::malformed(error.to_string()))?;
    let mut band = BandFile::new(src, &reader);

    for (level, file_level) in (0..shape.mip_levels).zip(reader.levels()) {
        let [width, height, images] = shape.level_size(level);
        let rows = height.div_ceil(BLOCK_SIDE);
        let band_rows = band_rows(width);
        let mut blocks = LevelReader::new(&file_level, header.supercompression)?;

        for _ in 0..images {
            for first_row in (0..rows).step_by(band_rows as usize) {
                // The last band can have fewer rows, and end part-way through a block.
                let band_height = (band_rows * BLOCK_SIDE).min(height - first_row * BLOCK_SIDE);
                blocks.fill().await.map_err(|error| unreadable(level, &error))?;
                blocks.read_exact(band.blocks_mut([width, band_height])).map_err(|error| unreadable(level, &error))?;

                let written = band
                    .transcode(target, dst)
                    .map_err(|error| failed(&error, format_args!("its mip level {level}")))?;
                dst = &mut dst[written..];
                yield_if_due().await;
            }
        }
        blocks.finish(level)?;
    }
    debug_assert!(dst.is_empty(), "the texture is larger than its images");
    Ok(())
}

/// Returns how many block rows go in a band of an image this wide.
fn band_rows(width: u32) -> u32 {
    (BAND_BLOCKS / width.div_ceil(BLOCK_SIDE)).clamp(1, BAND_ROWS)
}

/// A KTX2 file of one image and one level, which holds a band of a UASTC image's blocks. It's written over for each
/// band.
struct BandFile {
    bytes: Vec<u8>,

    /// Where the blocks start.
    blocks_start: usize,
}

impl BandFile {
    /// Where a file's level index starts, straight after its header.
    const INDEX_START: usize = 80;

    /// Where the format description goes, straight after the index's one entry.
    const DESCRIPTION_START: usize = Self::INDEX_START + 24;

    /// Returns a file for bands of `original`, with its format and description.
    fn new(original: &[u8], reader: &Reader<&[u8]>) -> Self {
        let index = reader.header().index;
        // The reader has checked that it's inside the file.
        let description = &original[index.dfd_byte_offset as usize..][..index.dfd_byte_length as usize];

        let mut bytes = original[..Self::INDEX_START].to_vec();
        // No key/value data, and no supercompression global data.
        bytes[56..Self::INDEX_START].fill(0);
        bytes.resize(Self::DESCRIPTION_START, 0);
        bytes.extend_from_slice(description);
        // A level starts at a multiple of its block's size.
        let blocks_start = bytes.len().next_multiple_of(UASTC_BLOCK_BYTES);
        bytes.resize(blocks_start, 0);

        let mut file = Self { bytes, blocks_start };
        file.set_u32(28, 0); // Depth.
        file.set_u32(32, 0); // Layers.
        file.set_u32(36, 1); // Faces.
        file.set_u32(40, 1); // Levels.
        file.set_u32(44, 0); // Supercompression, which the blocks are given without.
        file.set_u32(48, Self::DESCRIPTION_START as u32);
        file
    }

    /// Makes the band this size in pixels, and returns where its blocks go. They hold the last band's until they're
    /// written.
    fn blocks_mut(&mut self, [width, height]: [u32; 2]) -> &mut [u8] {
        self.set_u32(20, width);
        self.set_u32(24, height);
        let blocks = width.div_ceil(BLOCK_SIDE) as usize * height.div_ceil(BLOCK_SIDE) as usize;
        let length = blocks * UASTC_BLOCK_BYTES;
        // Where the level is, its length, and its length once unpacked.
        let entry = [self.blocks_start, length, length].map(|field| (field as u64).to_le_bytes()).concat();
        self.bytes[Self::INDEX_START..Self::DESCRIPTION_START].copy_from_slice(&entry);
        self.bytes.resize(self.blocks_start + length, 0);
        &mut self.bytes[self.blocks_start..]
    }

    /// Transcodes the band to the start of `dst`, and returns how many bytes it took.
    fn transcode(&self, target: TargetFormat, dst: &mut [u8]) -> Result<usize, basisu::Error> {
        let transcoder = Transcoder::new(&self.bytes)?;
        transcoder.transcode_into(0, target, DecodeFlags::NONE, dst)?;
        transcoder.output_size(0, target)
    }

    fn set_u32(&mut self, start: usize, value: u32) {
        self.bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// Returns the load's error for one of `basisu`'s, about this part of the file.
fn failed(error: &basisu::Error, part: impl std::fmt::Display) -> ImageError {
    match error {
        // The probe finds video by its key, and this is one that lacks it.
        basisu::Error::VideoRequiresState => ImageError::Unsupported(UnsupportedReason::Animated),
        // What it gives for damaged blocks too, and the format was picked from those that it supports.
        basisu::Error::UnsupportedFeature(_) => ImageError::malformed(format!("{part} can't be transcoded")),
        error => ImageError::malformed(format!("{part} can't be transcoded: {error:?}")),
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use geeb_core_files::poll_once;

    use super::*;

    /// Transcodes a file of 16×16 layers with 5 levels, whichever way they're stored.
    fn transcoded(file: &[u8], layers: u32, target: TargetFormat) -> Result<Vec<u8>, ImageError> {
        let header = ImageHeaderInfo::probe(file)?;
        let shape = TextureShape {
            size: [16, 16, layers],
            tile: [16, 16],
            grid: [1, 1],
            mip_levels: header.mip_levels,
            mips_halve_depth: false,
        };
        let blocks: u32 = (0..shape.mip_levels).map(|level| (4 >> level).max(1_u32).pow(2) * layers).sum();
        let mut texture = vec![0; blocks as usize * target.bytes_per_block_or_pixel()];
        {
            let mut decode = pin!(decode(&mut texture, file, target, &header, shape));
            // It yields whenever its time is up.
            while poll_once(decode.as_mut()).transpose()?.is_none() {}
        }
        Ok(texture)
    }

    #[test]
    fn wider_images_have_fewer_rows_in_a_band() {
        for (width, rows) in [(1, 16), (16, 16), (2048, 16), (2052, 15), (4096, 8), (8192, 4), (1 << 20, 1)] {
            assert_eq!(band_rows(width), rows, "{width}");
        }
    }

    #[test]
    fn layers_are_transcoded_one_after_another() {
        let etc1s = include_bytes!("../../test_data/basis/etc1s-array.ktx2");
        let bc1 = include_bytes!("../../test_data/basis/expected/etc1s-array.bc1");
        assert!(transcoded(etc1s, 3, TargetFormat::Bc1Rgb).expect("the file is valid") == bc1);

        let uastc = include_bytes!("../../test_data/basis/uastc-array.ktx2");
        let bc7 = include_bytes!("../../test_data/basis/expected/uastc-array.bc7");
        assert!(transcoded(uastc, 3, TargetFormat::Bc7Rgba).expect("the file is valid") == bc7);
    }

    #[test]
    fn a_video_without_its_key_is_still_animated() {
        let mut video = include_bytes!("../../test_data/basis/reject-video.ktx2").to_vec();
        let key = b"KTXanimData";
        let start = video.windows(key.len()).position(|bytes| bytes == key).expect("it has the key");
        video[start] = b'X';
        assert!(!ImageHeaderInfo::probe(&video).expect("the file is valid").is_animated);
        let error = transcoded(&video, 3, TargetFormat::Bc1Rgb);
        assert!(matches!(error, Err(ImageError::Unsupported(UnsupportedReason::Animated))), "{error:?}");
    }
}
