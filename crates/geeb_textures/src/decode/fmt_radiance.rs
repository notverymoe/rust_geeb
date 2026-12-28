//! Reads the rows of Radiance (`.hdr`) files, one at a time. They follow the header, which
//! [`probe::fmt_radiance`](crate::probe::fmt_radiance) reads.
//!
//! A row is 4-byte pixels: 8 bits each of red, green and blue, and an exponent they share. An exponent of 0 is
//! black. It's packed in one of two ways, and a file can mix them:
//!
//! - **By channel,** for rows of 8 to 32767 pixels: `2 2`, the width in 15 bits, and then each channel on its own,
//!   as runs. A count over 128 repeats the next byte that many times, less 128, and any other is followed by that
//!   many bytes.
//! - **By pixel,** the older way: plain pixels, where red, green and blue all being 1 repeats the pixel before as
//!   many times as the exponent says. Repeats straight after each other add up, each worth 256 times the last.

use std::sync::LazyLock;

use geeb_core_jobs::yield_if_due;

use crate::{
    error::ImageError,
    load::Format,
    probe::{
        ChannelOrder, Channels,
        fmt_radiance::{Header, read_header},
    },
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// Decodes a file into the texture, as linear light.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    format: Format,
    placement: Placement,
    index: u8,
) -> Result<(), ImageError> {
    let (Header { width, .. }, mut data) = read_header(src)?;
    let mut converter = RowConverter::new(Samples::F32Le, format);
    let writer = PixelWriter::new(format, index, Channels::Rgb, ChannelOrder::Rgb);

    let scales = &*SCALES;
    let mut packed = vec![[0; 4]; width as usize];
    let mut pixels = Vec::with_capacity(packed.len() * 3 * size_of::<f32>());
    for row in 0..placement.rows() {
        data = read_row(data, &mut packed)?;

        pixels.clear();
        pixels.extend(
            packed
                .iter()
                .flat_map(|&[r, g, b, exponent]| {
                    let scale = scales[usize::from(exponent)];
                    [r, g, b].map(|value| (f32::from(value) * scale).to_le_bytes())
                })
                .flatten(),
        );

        let line = Line { row, first_column: 0, spacing: 1 };
        writer.write_line(dst, &placement, line, converter.convert(&pixels));
        yield_if_due().await;
    }
    Ok(())
}

/// Reads one row's pixels into `row`, which is the image's width, and returns the data after it.
fn read_row<'a>(data: &'a [u8], row: &mut [[u8; 4]]) -> Result<&'a [u8], ImageError> {
    if let [2, 2, high @ 0..128, low, rest @ ..] = data
        && (8..32768).contains(&row.len())
    {
        if usize::from(u16::from_be_bytes([*high, *low])) != row.len() {
            return Err(ImageError::malformed("one of its rows has a different width"));
        }
        read_channels(rest, row)
    } else {
        read_pixels(data, row)
    }
}

/// Reads a row packed by channel, after the width.
fn read_channels<'a>(mut data: &'a [u8], row: &mut [[u8; 4]]) -> Result<&'a [u8], ImageError> {
    for channel in 0..4 {
        let mut unread = &mut row[..];
        while !unread.is_empty() {
            let (&count, rest) = data.split_first().ok_or_else(cut_short)?;
            let is_repeat = count > 128;
            let length = usize::from(if is_repeat { count - 128 } else { count });
            if length == 0 {
                return Err(ImageError::malformed("one of its runs is empty"));
            }
            let (run, after) = unread.split_at_mut_checked(length).ok_or_else(run_too_long)?;

            // Taking a run's bytes together, rather than one by one, is most of what makes this fast.
            let (values, rest) = rest.split_at_checked(if is_repeat { 1 } else { length }).ok_or_else(cut_short)?;
            if is_repeat {
                for pixel in run {
                    pixel[channel] = values[0];
                }
            } else {
                for (pixel, &value) in run.iter_mut().zip(values) {
                    pixel[channel] = value;
                }
            }
            unread = after;
            data = rest;
        }
    }
    Ok(data)
}

/// Reads a row packed by pixel, or not packed at all.
fn read_pixels<'a>(mut data: &'a [u8], row: &mut [[u8; 4]]) -> Result<&'a [u8], ImageError> {
    let mut filled = 0;
    let mut shift = 0;
    while filled < row.len() {
        let (&pixel, rest) = data.split_first_chunk().ok_or_else(cut_short)?;
        data = rest;
        if let [1, 1, 1, count] = pixel {
            let Some(&previous) = row[..filled].last() else {
                return Err(ImageError::malformed("one of its rows starts by repeating a pixel"));
            };
            // A shift this far is a run of zeros, or one that's too long anyway.
            let length = usize::from(count).checked_mul(1_usize.checked_shl(shift).unwrap_or(0));
            let end = length.and_then(|length| filled.checked_add(length)).ok_or_else(run_too_long)?;
            row.get_mut(filled..end).ok_or_else(run_too_long)?.fill(previous);
            filled = end;
            shift += 8;
        } else {
            row[filled] = pixel;
            filled += 1;
            shift = 0;
        }
    }
    Ok(data)
}

/// What to multiply a pixel's red, green and blue by for each exponent, to get linear light.
///
/// It's filled on first use and shared by every decode. Take a reference once per image rather than per pixel,
/// since each access checks that it's filled.
static SCALES: LazyLock<[f32; 256]> = LazyLock::new(|| {
    // The exponent is stored 128 too high, and the 8 bits of each channel are a fraction of 256. The smallest
    // powers fit `f32`, but only `f64` can work them out.
    std::array::from_fn(|exponent| if exponent == 0 { 0.0 } else { 2.0_f64.powi(exponent as i32 - 128 - 8) as f32 })
});

/// Returns the error for a file that ends too soon.
fn cut_short() -> ImageError {
    ImageError::malformed("it ends early")
}

/// Returns the error for a run that doesn't fit its row.
fn run_too_long() -> ImageError {
    ImageError::malformed("one of its runs goes past the end of its row")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a grey pixel.
    const fn grey(value: u8, exponent: u8) -> [u8; 4] {
        [value, value, value, exponent]
    }

    /// Reads a row of `width` pixels, with how many bytes were left after it.
    fn row(data: &[u8], width: usize) -> Result<(Vec<[u8; 4]>, usize), ImageError> {
        let mut row = vec![[0; 4]; width];
        let left = read_row(data, &mut row)?.len();
        Ok((row, left))
    }

    /// Returns whether `result` is a malformed file's error.
    fn is_malformed<T>(result: &Result<T, ImageError>) -> bool {
        matches!(result, Err(ImageError::Malformed(_)))
    }

    #[test]
    fn a_row_packed_by_channel_mixes_repeats_and_bytes() {
        let data = [2, 2, 0, 8, 136, 9, 3, 1, 2, 3, 133, 4, 136, 7, 129, 128, 135, 129, 0xAA];
        let (row, left) = row(&data, 8).expect("the row is valid");
        let greens = [1, 2, 3, 4, 4, 4, 4, 4];
        for (index, (pixel, green)) in row.into_iter().zip(greens).enumerate() {
            assert_eq!(pixel, [9, green, 7, if index == 0 { 128 } else { 129 }]);
        }
        assert_eq!(left, 1);
    }

    #[test]
    fn a_row_packed_by_pixel_repeats_the_one_before() {
        let data = [grey(200, 129), grey(100, 129), grey(1, 3), grey(50, 129)].concat();
        let (pixels, left) = row(&data, 6).expect("the row is valid");
        assert_eq!(pixels[..2], [grey(200, 129), grey(100, 129)]);
        assert_eq!(pixels[2..], [grey(100, 129), grey(100, 129), grey(100, 129), grey(50, 129)]);
        assert_eq!(left, 0);

        // The second repeat counts in 256s.
        let (pixels, _) = row(&[grey(9, 128), grey(1, 2), grey(1, 1)].concat(), 259).expect("the row is valid");
        assert_eq!(pixels, vec![grey(9, 128); 259]);
    }

    #[test]
    fn a_row_too_narrow_to_pack_by_channel_is_plain() {
        // It would read as a width otherwise.
        let (pixels, _) = row(&[2, 2, 0, 1], 1).expect("the row is valid");
        assert_eq!(pixels, [[2, 2, 0, 1]]);
    }

    #[test]
    fn damaged_rows_are_malformed() {
        // Another width, an empty run, one that's too long, and a row that ends early.
        assert!(is_malformed(&row(&[2, 2, 0, 9, 136, 0], 8)));
        assert!(is_malformed(&row(&[2, 2, 0, 8, 0], 8)));
        assert!(is_malformed(&row(&[2, 2, 0, 8, 137, 0], 8)));
        assert!(is_malformed(&row(&[2, 2, 0, 8, 136, 0, 5, 1, 2], 8)));
        // The same packed by pixel, and a repeat with nothing before it.
        assert!(is_malformed(&row(&[grey(9, 128), grey(1, 2)].concat(), 2)));
        assert!(is_malformed(&row(&grey(9, 128), 2)));
        assert!(is_malformed(&row(&grey(1, 1), 1)));
        // Repeats of nothing never fill the row, however many there are.
        assert!(is_malformed(&row(&[vec![grey(9, 128)], vec![grey(1, 0); 20]].concat().concat(), 2)));
    }

    #[test]
    fn scales_cover_every_exponent() {
        let scales = &*SCALES;
        assert_eq!(scales[0], 0.0);
        // Half of the full 8 bits, so 128 at this exponent is 1.
        assert_eq!(128.0 * scales[129], 1.0);
        assert_eq!(scales[129 + 40], scales[129] * 2.0_f32.powi(40));
        assert_eq!(scales[129 - 40], scales[129] / 2.0_f32.powi(40));
        assert!(scales.iter().skip(1).all(|scale| *scale > 0.0 && scale.is_finite()));
    }

    #[test]
    fn a_count_of_128_is_bytes_rather_than_a_repeat() {
        let bytes: Vec<u8> = (0..128).collect();
        let mut data = vec![2, 2, 0, 128];
        for _ in 0..4 {
            data.push(128);
            data.extend(&bytes);
        }
        let (row, left) = row(&data, 128).expect("the row is valid");
        assert!(row.iter().zip(bytes).all(|(pixel, value)| *pixel == [value; 4]));
        assert_eq!(left, 0);
    }

    #[test]
    fn a_file_decodes_to_linear_floats() {
        use std::pin::pin;

        use geeb_core_files::poll_once;

        use crate::load::TexMapRgba;

        // Two rows of two, bottom row first. 128 at an exponent of 129 is 1.
        let rows = [[128, 64, 0, 129], [128, 128, 128, 130], [0, 0, 0, 0], [128, 0, 0, 128]].concat();
        let file = [b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n+Y 2 +X 2\n".as_slice(), &rows].concat();
        let decode_to = |texture: &mut [u8], file: &[u8]| {
            let placement = Placement::new(crate::probe::Orientation::FlipY, [2, 2], [2, 2], 1, 16);
            let mut decode = pin!(decode(texture, file, Format::Rgba32Float(TexMapRgba::RGBA), placement, 0));
            // It yields whenever its time is up.
            loop {
                if let Some(result) = poll_once(decode.as_mut()) {
                    return result;
                }
            }
        };

        let mut texture = vec![0; 4 * 16];
        decode_to(&mut texture, &file).expect("the file is valid");
        let floats: Vec<f32> = texture.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect();
        assert_eq!(floats[..8], [0.0, 0.0, 0.0, 1.0, 0.5, 0.0, 0.0, 1.0]);
        assert_eq!(floats[8..], [1.0, 0.5, 0.0, 1.0, 2.0, 2.0, 2.0, 1.0]);

        assert!(is_malformed(&decode_to(&mut texture, &file[..file.len() - 1])));
    }
}
