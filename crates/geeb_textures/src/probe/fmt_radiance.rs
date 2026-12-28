//! Probes Radiance (`.hdr`) files.
//!
//! A Radiance file is a text header, a line with the size, and then the pixels, a row at a time
//! ([`decode::fmt_radiance`](crate::decode::fmt_radiance)):
//!
//! - **The header** starts with `#?RADIANCE` or `#?RGBE` and ends at an empty line. Its lines are `NAME=value`,
//!   comments starting with `#`, or the commands that made the image. `FORMAT` says whether pixels are RGB
//!   (`32-bit_rle_rgbe`) or CIE XYZ (`32-bit_rle_xyze`), which isn't supported.
//! - **The size,** such as `-Y 1024 +X 2048`. The first axis is the one that goes from row to row, and the signs
//!   say which way each runs, so this one is top to bottom, then left to right. The eight ways to write it are the
//!   eight orientations.
//!
//! `EXPOSURE` in the header is ignored, as most readers do, so pixels are as stored.

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType,
    TransferFunction,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let (header, _) = read_header(data)?;

    Ok(ImageHeaderInfo {
        kind: ImageKind::Radiance,
        width: header.width,
        height: header.height,
        depth: 1,
        orientation: header.orientation,
        channels: Channels::Rgb,
        encoding: Encoding::Pixels(PixelEncoding {
            // Stored in 8 with a shared exponent, whose range needs 32-bit floats.
            bits_per_channel: 32,
            sample_type: SampleType::Float,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: Some(TransferFunction::Linear),
        is_premultiplied: false,
        is_animated: false,
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
        transient_bytes: ImageHeaderInfo::row_bytes(header.width, Channels::Rgb),
    })
}

/// What a file's header gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// How many pixels a row has, before the orientation is applied.
    pub width: u32,
    /// How many rows there are, before the orientation is applied.
    pub height: u32,
    pub orientation: Orientation,
}

/// Reads the header, and returns it with the data after it, which is the rows.
pub(crate) fn read_header(data: &[u8]) -> Result<(Header, &[u8]), ImageError> {
    let (signature, mut data) = split_line(data)?;
    if !matches!(signature.trim_ascii_end(), b"#?RADIANCE" | b"#?RGBE") {
        return Err(ImageError::malformed("its first line isn't a Radiance signature"));
    }

    loop {
        let (line, rest) = split_line(data)?;
        data = rest;
        if line.is_empty() {
            break;
        }
        match line.strip_prefix(b"FORMAT=").map(<[u8]>::trim_ascii) {
            // Another line, or a file that doesn't say, which is taken as RGB.
            None | Some(b"32-bit_rle_rgbe") => {}
            Some(b"32-bit_rle_xyze") => return Err(ImageError::unsupported("its colour is CIE XYZ rather than RGB")),
            Some(format) => {
                return Err(ImageError::unsupported(format!("its pixel format is \"{}\"", format.escape_ascii())));
            }
        }
    }

    let (size, data) = split_line(data)?;
    let header = parse_size(size)
        .ok_or_else(|| ImageError::malformed(format!("its size line is \"{}\"", size.escape_ascii())))?;
    Ok((header, data))
}

/// Splits off the first line, without its ending.
fn split_line(data: &[u8]) -> Result<(&[u8], &[u8]), ImageError> {
    let end = data
        .iter()
        .position(|&byte| byte == b'\n')
        .ok_or_else(|| ImageError::malformed("it ends before its header does"))?;
    let line = &data[..end];
    Ok((line.strip_suffix(b"\r").unwrap_or(line), &data[end + 1..]))
}

/// Parses the line with the size and orientation, or returns `None` if it isn't one.
fn parse_size(line: &[u8]) -> Option<Header> {
    let words: Vec<_> = str::from_utf8(line).ok()?.split_ascii_whitespace().collect();
    let [rows, height, columns, width] = words[..] else { return None };
    let orientation = match (rows, columns) {
        ("-Y", "+X") => Orientation::Upright,
        ("-Y", "-X") => Orientation::FlipX,
        ("+Y", "-X") => Orientation::Rotate180,
        ("+Y", "+X") => Orientation::FlipY,
        ("+X", "-Y") => Orientation::Transpose,
        ("-X", "-Y") => Orientation::Rotate90,
        ("-X", "+Y") => Orientation::Transverse,
        ("+X", "+Y") => Orientation::Rotate270,
        _ => return None,
    };
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    (width > 0 && height > 0).then_some(Header { width, height, orientation })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_gives_the_stored_size_and_the_orientation() {
        let header = probe(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-X 3 -Y 5\n").expect("the header is valid");
        assert_eq!((header.kind, header.width, header.height), (ImageKind::Radiance, 5, 3));
        assert_eq!((header.orientation, header.channels), (Orientation::Rotate90, Channels::Rgb));
        assert!(matches!(
            header.encoding,
            Encoding::Pixels(PixelEncoding { bits_per_channel: 32, sample_type: SampleType::Float, .. })
        ));
    }

    #[test]
    fn both_signatures_are_recognised() {
        for signature in ["#?RADIANCE", "#?RGBE"] {
            let data = format!("{signature}\n\n-Y 3 +X 5\n");
            let header = ImageHeaderInfo::probe(data.as_bytes()).expect("the header is valid");
            assert_eq!(header.kind, ImageKind::Radiance, "{signature}");
        }
    }

    #[test]
    fn a_header_gives_the_size_and_leaves_the_rows() {
        let data = b"#?RADIANCE\n# A comment\npfilt -1\nFORMAT=32-bit_rle_rgbe\nEXPOSURE=2\n\n-Y 3 +X 5\nrows";
        let (header, rows) = read_header(data).expect("the header is valid");
        assert_eq!(header, Header { width: 5, height: 3, orientation: Orientation::Upright });
        assert_eq!(rows, b"rows");

        // The other signature, Windows line endings, and no format.
        let (header, rows) = read_header(b"#?RGBE\r\n\r\n-Y 3 +X 5\r\nrows").expect("the header is valid");
        assert_eq!((header.width, header.height, rows), (5, 3, b"rows".as_slice()));
    }

    #[test]
    fn the_axes_give_the_orientation() {
        for (size, orientation) in [
            ("-Y 3 +X 5", Orientation::Upright),
            ("-Y 3 -X 5", Orientation::FlipX),
            ("+Y 3 -X 5", Orientation::Rotate180),
            ("+Y 3 +X 5", Orientation::FlipY),
            ("+X 3 -Y 5", Orientation::Transpose),
            ("-X 3 -Y 5", Orientation::Rotate90),
            ("-X 3 +Y 5", Orientation::Transverse),
            ("+X 3 +Y 5", Orientation::Rotate270),
        ] {
            // Rows are 5 long whichever axis they follow.
            assert_eq!(parse_size(size.as_bytes()), Some(Header { width: 5, height: 3, orientation }), "{size}");
        }
        for size in
            ["", "-Y 3", "-Y 3 +Y 5", "-Y 0 +X 5", "-Y 3 +X 0", "-Y -3 +X 5", "-Y 3 +X 5 6", "-Y 99999999999 +X 5"]
        {
            assert_eq!(parse_size(size.as_bytes()), None, "{size}");
        }
    }

    #[test]
    fn other_pixel_formats_are_unsupported() {
        for format in ["32-bit_rle_xyze", "64-bit"] {
            let data = format!("#?RADIANCE\nFORMAT={format}\n\n-Y 1 +X 1\n");
            assert!(matches!(read_header(data.as_bytes()), Err(ImageError::Unsupported(_))), "{format}");
        }
    }

    #[test]
    fn a_header_that_ends_early_or_has_no_size_is_malformed() {
        for data in ["", "#?RADIANCE", "#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n", "#?RADIANCE\n\n", "#?RADIANCE\n\nrows\n"]
        {
            assert!(matches!(read_header(data.as_bytes()), Err(ImageError::Malformed(_))), "{data:?}");
        }
    }
}
