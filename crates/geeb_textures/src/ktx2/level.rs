//! Reads a mip level, which is packed on its own, with Zstandard or zlib, or not at all.
//!
//! It's unpacked as it's read, so only what the packing refers back to is kept: 32 KiB for zlib, and for Zstandard as
//! much as the file says, usually 8 MiB or less, and never much more than the level. The probe counts it.

use std::io::Read;

use flate2::read::ZlibDecoder;
use geeb_core_jobs::yield_if_due;
use ktx2::Level;
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder, errors::FrameDecoderError};

use crate::{error::ImageError, probe::Supercompression};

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

/// Returns the error for a level that can't be unpacked.
pub(crate) fn unreadable(level: u32, error: &std::io::Error) -> ImageError {
    ImageError::malformed(format!("its mip level {level} can't be read: {error}"))
}

/// Returns the window a Zstandard frame's descriptor byte stands for, which is an exponent and eighths. It's how far
/// back the frame can refer.
const fn zstd_window(descriptor: u8) -> u64 {
    let base = 1_u64 << (10 + (descriptor >> 3));
    base + base / 8 * (descriptor & 7) as u64
}

/// Returns about how much memory unpacking a Zstandard frame of `unpacked` bytes takes, which is what it can refer back
/// to.
pub(crate) fn zstd_history_bytes(frame: &[u8], unpacked: u64) -> u64 {
    // After the magic number, a byte of flags, and then the window's size, unless the flags say the window is all of the
    // data.
    let window = match frame {
        [0x28, 0xB5, 0x2F, 0xFD, flags, window, ..] if flags & 0x20 == 0 => zstd_window(*window),
        _ => u64::MAX,
    };
    // The decoder keeps it in a power of two, which it doubles as it fills up, with the last one still there.
    let kept = window.min(unpacked);
    kept.checked_next_power_of_two().map_or(u64::MAX, |buffer| buffer + buffer / 2)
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

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use geeb_core_files::poll_once;
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    use super::*;
    use crate::ktx2::testing::endless;

    #[test]
    fn a_level_reads_the_same_with_and_without_being_filled_first() {
        // Several of Zstandard's blocks.
        let level: Vec<u8> = (0..300_000_u32).map(|index| (index.wrapping_mul(index) / 7) as u8).collect();
        let packed = compress_to_vec(&level[..], CompressionLevel::Fastest);
        let level_index = Level { data: &packed, uncompressed_byte_length: level.len() as u64 };
        for is_filled in [false, true] {
            let mut reader = LevelReader::new(&level_index, Some(Supercompression::Zstd)).expect("the frame is valid");
            if is_filled {
                let mut fill = pin!(reader.fill());
                while poll_once(fill.as_mut()).transpose().expect("the frame is valid").is_none() {}
            }
            let LevelReader::Zstd(decoder, _) = &reader else { panic!("it's Zstandard") };
            assert_eq!(decoder.can_collect() > 0, is_filled, "filling is what unpacks ahead of a read");

            let mut read = Vec::new();
            reader.read_to_end(&mut read).expect("the frame is valid");
            assert!(read == level);
        }
    }

    #[test]
    fn a_window_is_an_exponent_and_eighths() {
        for (descriptor, window) in [(0, 1024), (1, 1152), (7, 1920), (8, 2048), (13 << 3 | 4, 12 << 20)] {
            assert_eq!(zstd_window(descriptor), window, "{descriptor}");
        }
    }

    #[test]
    fn a_frame_without_a_window_refers_back_to_all_of_its_data() {
        // The next byte is its window, which is 1 KiB, or part of its size.
        let history = |flags| zstd_history_bytes(&[0x28, 0xB5, 0x2F, 0xFD, flags, 0, 0], 1 << 20);
        assert_eq!(history(0), 1024 + 512);
        assert_eq!(history(0x20), (1 << 20) + (1 << 19));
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

        // One that's all of its data, which it says is 1 GiB.
        assert!(start_zstd(&endless(&[0xA0, 0, 0, 0, 0x40], 16), 128).is_err());
    }
}
