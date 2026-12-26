//! Which images go to the browser. It's pure, so its tests run natively too.
//!
//! It only gets those it gives the same pixels for as the Rust decoders, bar the rounding of lossy colour:
//!
//! - **Opaque ones,** since browsers multiply colour by alpha, which can't be undone exactly.
//! - **8 bits per channel or fewer,** since it only gives 8.
//! - **Upright ones.** Chromium says how a JPEG or PNG is turned and Firefox turns it, and neither mentions a WebP's
//!   turn.
//! - **Whole files,** since Firefox decodes what there is of one that's cut short, and says it's complete.

use crate::probe::{Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType};

/// The longest side to give the browser. Chromium fails somewhere between this and twice as much.
const MAX_SIDE: u32 = 16384;

/// About how many bytes are copied into or out of the browser at a time, which takes around a millisecond.
pub(crate) const COPY_BYTES: usize = 2 * 1024 * 1024;

/// How many bytes a pixel is in every format that's read from the browser.
pub(crate) const PIXEL_BYTES: usize = 4;

/// Returns how many rows of an image this wide are copied out of the browser at a time.
///
/// It's an even number, since the rows of a YUV frame share their colour in pairs. Chromium gives wrong colours for half
/// a pair rather than an error.
pub(crate) const fn band_rows(width: usize) -> usize {
    (COPY_BYTES / (width * PIXEL_BYTES)).next_multiple_of(2)
}

/// Returns the MIME type to decode an image as in the browser, or `None` if it's for its Rust decoder.
pub(crate) fn browser_type(header: &ImageHeaderInfo, file: &[u8]) -> Option<&'static str> {
    let is_8_bit = matches!(
        header.encoding,
        Encoding::Pixels(PixelEncoding { bits_per_channel: ..=8, sample_type: SampleType::Uint, .. })
    );
    let fits = header.width.max(header.height) <= MAX_SIDE;
    if header.channels.alpha() || !is_8_bit || !fits || header.orientation != Orientation::Upright {
        return None;
    }
    let (mime, is_whole) = match header.kind {
        ImageKind::Png => ("image/png", is_whole_png(file)),
        ImageKind::Jpeg => ("image/jpeg", is_whole_jpeg(file)),
        ImageKind::WebP => ("image/webp", is_whole_webp(file)),
        #[cfg(feature = "jxl")]
        ImageKind::JpegXl => ("image/jxl", is_whole_jxl(file)),
        _ => return None,
    };
    is_whole.then_some(mime)
}

/// Returns whether a PNG's chunks go all the way to the one that ends it.
fn is_whole_png(file: &[u8]) -> bool {
    // After the signature, each is a length, a name, the data and a checksum.
    let mut rest = file.get(8..).unwrap_or_default();
    while let [a, b, c, d, name @ ..] = rest {
        let length = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        let Some(after) = length.checked_add(4 + 4).and_then(|end| name.get(end..)) else { return false };
        if name.starts_with(b"IEND") {
            return true;
        }
        rest = after;
    }
    false
}

/// Returns whether a JPEG has the marker that ends it.
fn is_whole_jpeg(file: &[u8]) -> bool {
    // A thumbnail in the metadata has one too, but the image's scans come after that. Neither marker can be in a scan's
    // data, so whichever is last tells. It's at the very end of nearly every file.
    let end_or_scan = file.windows(2).rev().find(|marker| matches!(marker, [0xFF, 0xD9 | 0xDA]));
    end_or_scan == Some(&[0xFF, 0xD9])
}

/// Returns whether a WebP is as long as it says.
fn is_whole_webp(file: &[u8]) -> bool {
    // The size doesn't count itself or the `RIFF` before it.
    let size = file.get(4..).and_then(|rest| rest.first_chunk()).map(|size| u32::from_le_bytes(*size));
    size.is_some_and(|size| file.len() as u64 >= u64::from(size) + 8)
}

/// Returns whether a JPEG XL has all of its frames' data.
#[cfg(feature = "jxl")]
fn is_whole_jxl(mut file: &[u8]) -> bool {
    use jxl::api::{Event, JxlDecoder};

    // Each frame starts with the sizes of its parts, so the decoder can step over them without decoding any.
    let mut options = crate::probe::fmt_jxl::options();
    options.scan_frames_only = true;
    let mut decoder = JxlDecoder::new(options);
    loop {
        match decoder.process(&mut file, None, None) {
            Ok(Event::Complete) => return true,
            Ok(Event::NeedMoreInput { .. }) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::{ChannelOrder, Channels, testing::IMAGE};

    /// The signature, an empty chunk, and the one that ends a file.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\0IDATcrc!\0\0\0\0IEND\xAE\x42\x60\x82";

    /// An opaque image the browser can take.
    const OPAQUE: ImageHeaderInfo = ImageHeaderInfo { channels: Channels::Rgb, ..IMAGE };

    #[test]
    fn opaque_upright_8_bit_images_go_to_the_browser() {
        let encoding = |bits_per_channel, sample_type| {
            Encoding::Pixels(PixelEncoding { bits_per_channel, sample_type, channel_order: ChannelOrder::Rgb })
        };
        for header in [
            OPAQUE,
            ImageHeaderInfo { channels: Channels::Grey, ..OPAQUE },
            ImageHeaderInfo { encoding: encoding(1, SampleType::Uint), ..OPAQUE },
            ImageHeaderInfo { width: MAX_SIDE, height: MAX_SIDE, ..OPAQUE },
        ] {
            assert_eq!(browser_type(&header, PNG), Some("image/png"), "{header:?}");
        }
        for header in [
            ImageHeaderInfo { channels: Channels::Rgba, ..OPAQUE },
            ImageHeaderInfo { channels: Channels::GreyAlpha, ..OPAQUE },
            ImageHeaderInfo { encoding: encoding(16, SampleType::Uint), ..OPAQUE },
            ImageHeaderInfo { encoding: encoding(8, SampleType::Float), ..OPAQUE },
            ImageHeaderInfo { orientation: Orientation::Rotate180, ..OPAQUE },
            ImageHeaderInfo { width: MAX_SIDE + 1, ..OPAQUE },
            ImageHeaderInfo { height: MAX_SIDE + 1, ..OPAQUE },
            // Formats that browsers don't have.
            ImageHeaderInfo { kind: ImageKind::Ktx2, ..OPAQUE },
            ImageHeaderInfo { kind: ImageKind::OpenExr, ..OPAQUE },
            ImageHeaderInfo { kind: ImageKind::Radiance, ..OPAQUE },
        ] {
            assert_eq!(browser_type(&header, PNG), None, "{header:?}");
        }
        assert_eq!(browser_type(&OPAQUE, &PNG[..PNG.len() - 1]), None);
    }

    #[test]
    fn a_band_is_always_pairs_of_rows() {
        for width in 1..=MAX_SIDE as usize {
            let rows = band_rows(width);
            assert!(rows >= 2 && rows.is_multiple_of(2), "{width}");
        }
    }

    #[test]
    fn a_png_is_whole_once_its_last_chunk_is() {
        assert!(is_whole_png(PNG));
        assert!(is_whole_png(&[PNG, b"more"].concat()));
        for end in 0..PNG.len() {
            assert!(!is_whole_png(&PNG[..end]), "{end}");
        }
        // A chunk that says it's as long as can be.
        assert!(!is_whole_png(b"\x89PNG\r\n\x1a\n\xFF\xFF\xFF\xFFIDAT"));
    }

    #[test]
    fn a_jpeg_is_whole_once_its_scans_have_ended() {
        // A thumbnail with a scan and an end of its own, then the image's.
        let thumbnail = b"\xFF\xD8\xFF\xE1\0\x0A\xFF\xDA\0\x02\xFF\xD9".as_slice();
        let scan = b"\xFF\xDA\0\x02\x12\xFF\0\x34".as_slice();
        assert!(is_whole_jpeg(&[thumbnail, scan, b"\xFF\xD9"].concat()));
        assert!(is_whole_jpeg(&[thumbnail, scan, b"\xFF\xD9\0\0padding"].concat()));
        assert!(!is_whole_jpeg(&[thumbnail, scan].concat()));
        assert!(!is_whole_jpeg(&[thumbnail, scan, b"\xFF"].concat()));
        assert!(!is_whole_jpeg(b""));
    }

    #[test]
    fn a_webp_is_whole_at_the_length_it_says() {
        let file = b"RIFF\x08\0\0\0WEBPVP8 ".as_slice();
        assert!(is_whole_webp(file));
        assert!(!is_whole_webp(&file[..file.len() - 1]));
        assert!(!is_whole_webp(&file[..6]));
    }

    #[cfg(feature = "jxl")]
    #[test]
    fn a_jpeg_xl_is_whole_with_all_of_its_frames() {
        // 3 by 2 RGB pixels, from `cjxl`.
        let file = b"\xff\x0a\x08\x40\x10\x09\x08\x00\x01\x00\x74\x00\x4b\x18\x8b\x15\xc2\x01\x78\x93\x8b\x75\x81\x30\
            \x00\x84\x0a\x2a\x78\xe4\xe0\x34\x2a\x7c\xe4\x65\xc8\x86\x42\x90\x00";
        assert!(is_whole_jxl(file));
        for end in 0..file.len() {
            assert!(!is_whole_jxl(&file[..end]), "{end}");
        }
    }
}
