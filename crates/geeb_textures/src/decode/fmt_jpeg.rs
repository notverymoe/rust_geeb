//! Decodes JPEG files a few rows at a time.
//!
//! The rows of a progressive file all depend on its last scan, so nearly all of the work comes before the first row.
//! To yield during it, the decoder is only shown the file up to the next scan. It runs out of data there, keeps the
//! scans it has finished, and goes on from them once it's shown more.

use std::sync::atomic::{AtomicUsize, Ordering};

use geeb_core_jobs::yield_if_due;
use zune_jpeg::{
    JpegDecoder, ScanlineReadStatus, ScanlineStatus,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace},
};

use crate::{
    error::ImageError,
    load::Format,
    probe::{
        ChannelOrder, Channels,
        fmt_jpeg::{image_error, options},
    },
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// How many rows are read at once. It's the most a file codes together, bar unusual ones, which saves the decoder from
/// keeping rows of its own.
const BAND_ROWS: usize = 16;

/// Decodes a file whose probe gave `channels` into the texture.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    format: Format,
    channels: Channels,
    placement: Placement,
    index: u8,
) -> Result<(), ImageError> {
    let cut_short = || ImageError::malformed("it ends before its pixels do");

    // Anything but grey is turned into RGB, CMYK included.
    let color_space = if channels == Channels::Grey { ColorSpace::Luma } else { ColorSpace::RGB };
    let shown = AtomicUsize::new(src.len());
    let reader = ZCursor::new(Shown { file: src, end: &shown });
    let mut decoder = JpegDecoder::new_with_options(reader, options().jpeg_set_out_colorspace(color_space));
    decoder.decode_headers().map_err(image_error)?;
    if decoder.info().is_some_and(|info| info.sof.is_progressive()) {
        shown.store(next_scan(src, 0), Ordering::Relaxed);
    }

    let mut rows = decoder.scanline_output();
    if !matches!(rows.start().map_err(image_error)?, ScanlineStatus::Ready) {
        return Err(cut_short());
    }
    let row_bytes = rows.output_row_bytes().ok_or_else(|| ImageError::malformed("its rows are too long"))?;

    let mut converter = RowConverter::new(Samples::U8, format);
    let writer = PixelWriter::new(format, index, channels, ChannelOrder::Rgb);
    let mut band = vec![0; row_bytes * BAND_ROWS];
    let mut row = 0;
    while row < placement.rows() {
        let count = match rows.read_scanlines(&mut band, row_bytes).map_err(image_error)? {
            ScanlineReadStatus::RowsProcessed { rows } => rows,
            ScanlineReadStatus::Complete => return Ok(()),
            _ => {
                let end = shown.load(Ordering::Relaxed);
                if end == src.len() {
                    return Err(cut_short());
                }
                shown.store(next_scan(src, end), Ordering::Relaxed);
                yield_if_due().await;
                continue;
            }
        };
        for pixels in band.chunks_exact(row_bytes).take(count) {
            let line = Line { row, first_column: 0, spacing: 1 };
            writer.write_line(dst, &placement, line, converter.convert(pixels));
            row += 1;
        }
        yield_if_due().await;
    }
    Ok(())
}

/// A file as the decoder sees it, which is only up to `end`.
struct Shown<'a> {
    file: &'a [u8],

    /// Shared, since the decoder owns its reader. It's atomic only so that the job can move between threads.
    end: &'a AtomicUsize,
}

impl AsRef<[u8]> for Shown<'_> {
    fn as_ref(&self) -> &[u8] {
        &self.file[..self.end.load(Ordering::Relaxed)]
    }
}

/// Returns where the data of the first scan whose header is after `from` starts, or the file's end if there are no
/// more.
///
/// Stopping there rather than before the header matters, since the decoder only keeps its finished scans if it runs
/// out inside one. Bytes in other segments, such as a thumbnail's, can look like a scan's header. Stopping at those
/// makes the decoder do some work again, but changes nothing it gives.
fn next_scan(file: &[u8], from: usize) -> usize {
    file[from..]
        .windows(4)
        .position(|bytes| bytes.starts_with(&[0xFF, 0xDA]))
        .map(|at| from + at)
        // The marker, then the header, whose length counts itself.
        .map(|at| at + 2 + usize::from(u16::from_be_bytes([file[at + 2], file[at + 3]])))
        .map_or(file.len(), |start| start.min(file.len()))
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use geeb_core_files::poll_once;

    use super::*;
    use crate::{
        load::{TexMapR, TexMapRgba},
        probe::Orientation,
    };

    const R8: Format = Format::R8Unorm(TexMapR::R);
    const RGBA8: Format = Format::Rgba8Unorm(TexMapRgba::RGBA);

    /// Three flat 8 by 8 grey blocks of 20, 120 and 220, as six scans. From `cjpeg`, since `file` only writes baseline.
    const PROGRESSIVE: &[u8] =
        b"\xff\xd8\xff\xdb\x00\x43\x00\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\
        \x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\
        \x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\x01\xff\xc2\x00\x0b\x08\x00\x08\
        \x00\x18\x01\x01\x11\x00\xff\xc4\x00\x14\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\
        \x00\x09\xff\xda\x00\x08\x01\x01\x00\x00\x00\x01\x13\xd9\x06\x43\xff\xc4\x00\x14\x10\x01\x00\x00\x00\x00\
        \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x10\xff\xda\x00\x08\x01\x01\x00\x01\x05\x02\x7f\xff\xc4\x00\
        \x14\x10\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x10\xff\xda\x00\x08\x01\x01\x00\
        \x06\x3f\x02\x7f\xff\xc4\x00\x14\x10\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x10\
        \xff\xda\x00\x08\x01\x01\x00\x01\x3f\x21\x7f\xff\xda\x00\x08\x01\x01\x00\x00\x00\x10\x1f\xff\xc4\x00\x14\
        \x10\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x10\xff\xda\x00\x08\x01\x01\x00\x01\
        \x3f\x10\x7f\xff\xd9";

    /// Decodes a flat, upright file of this size.
    fn decoded(file: &[u8], format: Format, channels: Channels, size: [u32; 2]) -> Result<Vec<u8>, ImageError> {
        let mut texture = vec![0; (size[0] * size[1] * format.pixel_bytes()) as usize];
        let placement = Placement::new(Orientation::Upright, size, size, 1, format.pixel_bytes());
        {
            let mut decode = pin!(decode(&mut texture, file, format, channels, placement, 0));
            // It yields whenever its time is up.
            loop {
                if let Some(result) = poll_once(decode.as_mut()) {
                    break result?;
                }
            }
        }
        Ok(texture)
    }

    /// Returns a segment: its marker, its length, which counts itself, and its data.
    fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
        [[0xFF, marker].as_slice(), &(data.len() as u16 + 2).to_be_bytes(), data].concat()
    }

    /// Returns a file whose 8 by 8 blocks are each one flat colour, which `block` gives by column and row, as grey or
    /// as luminance and chroma. Flat blocks lose nothing.
    fn file<const N: usize>([width, height]: [u32; 2], block: impl Fn(u32, u32) -> [u8; N]) -> Vec<u8> {
        let components = N as u8;
        let mut frame = vec![8];
        frame.extend((height as u16).to_be_bytes());
        frame.extend((width as u16).to_be_bytes());
        frame.push(components);
        let mut scan = vec![components];
        for id in 1..=components {
            frame.extend([id, 0x11, 0]);
            scan.extend([id, 0]);
        }
        scan.extend([0, 63, 0]);
        // Every size of number has a 4-bit code, which is the size itself.
        let sizes: Vec<u8> = [0, 0, 0, 0, 12].into_iter().chain([0; 12]).chain(0..12).collect();
        // The only other code is a 0 bit, which ends a block.
        let ends: Vec<u8> = [0x10, 1].into_iter().chain([0; 15]).chain([0]).collect();

        let mut bits = Vec::new();
        let mut push = |value: u32, count: u32| bits.extend((0..count).rev().map(|bit| (value >> bit) & 1 == 1));
        let mut previous = [0; N];
        for row in 0..height.div_ceil(8) {
            for column in 0..width.div_ceil(8) {
                for (value, previous) in block(column, row).into_iter().zip(&mut previous) {
                    // A flat block's only number is 8 times its value, stored as the change from the last block's.
                    let average = (i32::from(value) - 128) * 8;
                    let change = average - *previous;
                    *previous = average;
                    let size = 32 - change.unsigned_abs().leading_zeros();
                    push(size, 4);
                    push(if change < 0 { change - 1 } else { change } as u32, size);
                    push(0, 1);
                }
            }
        }
        bits.resize(bits.len().next_multiple_of(8), true);
        let bytes = bits.chunks(8).map(|bits| bits.iter().fold(0, |byte, &bit| byte << 1 | u8::from(bit)));
        // A 0 after every 0xFF, so it isn't taken for a marker.
        let pixels = bytes.flat_map(|byte| if byte == 0xFF { vec![0xFF, 0] } else { vec![byte] }).collect();

        let tables = [segment(0xDB, &[&[0][..], &[1; 64]].concat()), segment(0xC4, &sizes), segment(0xC4, &ends)];
        [vec![0xFF, 0xD8], tables.concat(), segment(0xC0, &frame), segment(0xDA, &scan), pixels, vec![0xFF, 0xD9]]
            .concat()
    }

    #[test]
    fn grey_files_of_any_size_decode_row_by_row() {
        let value = |column: u32, row: u32| (column * 40 + row * 9 + 3) as u8;
        // One block, several bands, and sides that aren't whole blocks.
        for size in [[8, 8], [32, 48], [20, 37], [1, 1], [3, 17]] {
            let file = file(size, |column, row| [value(column, row)]);
            let expected: Vec<u8> = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| value(x / 8, y / 8))).collect();
            assert_eq!(decoded(&file, R8, Channels::Grey, size).expect("the file is valid"), expected, "{size:?}");
        }
    }

    #[test]
    fn colour_comes_out_as_rgb() {
        // Red, green and blue as luminance and chroma.
        let colors = [[76, 85, 255], [150, 44, 21], [29, 255, 107]];
        let file = file([24, 8], |column, _| colors[column as usize]);
        let pixels = decoded(&file, RGBA8, Channels::Rgb, [24, 8]).expect("the file is valid");
        for (column, expected) in [[255_u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]].into_iter().enumerate() {
            let pixel = &pixels[column * 8 * 4..][..4];
            // Chroma is rounded, so it's a little off.
            assert!(pixel.iter().zip(expected).all(|(found, expected)| found.abs_diff(expected) <= 2), "{pixel:?}");
        }
    }

    /// Returns where each scan's data starts.
    fn scans(file: &[u8]) -> Vec<usize> {
        let starts = std::iter::successors(Some(next_scan(file, 0)), |&start| Some(next_scan(file, start)));
        starts.take_while(|&start| start < file.len()).collect()
    }

    #[test]
    fn a_progressive_file_decodes_a_scan_at_a_time() {
        let expected: Vec<u8> = (0..8).flat_map(|_| [[20; 8], [120; 8], [220; 8]].concat()).collect();
        let decode = |file: &[u8]| decoded(file, R8, Channels::Grey, [24, 8]);
        assert_eq!(decode(PROGRESSIVE).expect("the file is valid"), expected);

        // Metadata that looks like scans, which the decoder is then stopped at for nothing.
        let metadata = segment(0xEF, &[0xFF, 0xDA, 0, 8].repeat(20));
        let decoy = [&PROGRESSIVE[..2], &metadata, &PROGRESSIVE[2..]].concat();
        assert!(scans(&decoy).len() > scans(PROGRESSIVE).len());
        assert_eq!(decode(&decoy).expect("the file is valid"), expected);

        // One that ends where it would have been stopped anyway is still cut short.
        for end in scans(PROGRESSIVE) {
            assert!(matches!(decode(&PROGRESSIVE[..end]), Err(ImageError::Malformed(_))), "{end}");
        }
    }

    #[test]
    fn a_scan_starts_after_its_header() {
        assert_eq!(scans(PROGRESSIVE).len(), 6);
        assert_eq!(next_scan(&[0, 0xFF, 0xDA, 0, 3, 9, 1, 2], 0), 6);
        // A header that goes past the end, one that's cut off, and none.
        assert_eq!(next_scan(&[0xFF, 0xDA, 0, 200], 0), 4);
        assert_eq!(next_scan(&[0xFF, 0xDA, 0], 0), 3);
        assert_eq!(next_scan(&[], 0), 0);
    }

    #[test]
    fn a_file_that_ends_early_is_an_error() {
        let file = file([64, 64], |column, row| [(column * 30 + row * 5) as u8]);
        let start = file.windows(2).position(|marker| marker == [0xFF, 0xDA]).expect("it has a scan") + 10;
        for end in [start, start + (file.len() - start) / 2] {
            let result = decoded(&file[..end], R8, Channels::Grey, [64, 64]);
            assert!(matches!(result, Err(ImageError::Malformed(_))), "{end} of {}", file.len());
        }
    }
}
