//! Probes WebP files.
//!
//! A WebP is a RIFF file: `RIFF`, the size, `WEBP`, then chunks, each a four-letter type, a little-endian size
//! and the data. The first chunk says which of three layouts it is:
//!
//! - `VP8 ` is a lossy image and nothing else: the first frame of a VP8 video, with no alpha.
//! - `VP8L` is a lossless image and nothing else. Its header has the size and whether alpha is used.
//! - `VP8X` is the extended layout. It holds flags for alpha, animation and metadata, and the canvas size, and
//!   the chunks after it hold the image. Lossy images with alpha use this one, with the alpha in its own
//!   `ALPH` chunk, and so do animations, with an `ANMF` chunk for each frame.
//!
//! Exif metadata, such as the orientation, has a chunk of its own at the end of an extended file.
//!
//! The samples are 8-bit in all three. Lossy colour is stored as YUV, and decodes to RGB.

use std::io::Cursor;

use image_webp::{DecodingError, WebPDecoder};

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType, exif,
};

/// The longest side of a single image.
const MAX_STILL_SIDE: u32 = 16384;

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let mut decoder = WebPDecoder::new(Cursor::new(data)).map_err(image_error)?;
    let (width, height) = decoder.dimensions();
    // An extended file can claim up to 16 million a side, but only an animation can fill that.
    if !decoder.is_animated() && width.max(height) > MAX_STILL_SIDE {
        return Err(ImageError::malformed(format!("it's {width}×{height}, which is more than its image can be")));
    }
    // Metadata that can't be read doesn't make the image any worse. Its size comes from the file, and it's allocated
    // before it's read, so it's held to what the file could have.
    decoder.set_memory_limit(data.len());
    let exif = decoder.exif_metadata().ok().flatten();

    // The whole image, along with what the decoder keeps until it's done.
    let half_bytes_per_pixel = match (decoder.is_lossy(), decoder.has_alpha()) {
        // RGB, and YUV with a chroma sample for every 4 pixels, and the packed data.
        (true, false) => 10,
        // RGBA, the same YUV, the alpha, and the lossless image it's stored as.
        (true, true) => 21,
        // RGB, and the RGBA it's decoded to.
        (false, false) => 14,
        // Decoded in place.
        (false, true) => 8,
    };

    Ok(ImageHeaderInfo {
        kind: ImageKind::WebP,
        width,
        height,
        depth: 1,
        orientation: exif.as_deref().map_or(Orientation::Upright, exif::orientation),
        channels: Channels::new(false, decoder.has_alpha()),
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel: 8,
            sample_type: SampleType::Uint,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: None,
        is_premultiplied: false,
        is_animated: decoder.is_animated(),
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
        transient_bytes: u64::from(width) * u64::from(height) * half_bytes_per_pixel / 2,
    })
}

/// Returns the image's error for one of the decoder's.
pub(crate) fn image_error(error: DecodingError) -> ImageError {
    match error {
        DecodingError::UnsupportedFeature(feature) => ImageError::unsupported(feature),
        error => ImageError::malformed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use image_webp::{ColorType, WebPEncoder};

    use super::*;

    /// Returns a 4×2 lossless WebP, with Exif metadata if it's given any.
    fn file(color: ColorType, exif: Option<Vec<u8>>) -> Vec<u8> {
        let samples = if matches!(color, ColorType::Rgba8) { 4 } else { 3 };
        let mut file = Vec::new();
        let mut encoder = WebPEncoder::new(&mut file);
        if let Some(exif) = exif {
            encoder.set_exif_metadata(exif);
        }
        encoder.encode(&vec![0; 4 * 2 * samples], 4, 2, color).expect("the image is valid");
        file
    }

    /// Returns a chunk, padded to an even length.
    fn chunk(name: &str, data: &[u8]) -> Vec<u8> {
        let size = u32::try_from(data.len()).expect("the chunk is small");
        let mut chunk = [name.as_bytes(), &size.to_le_bytes(), data].concat();
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        chunk
    }

    #[test]
    fn a_lossless_image_gives_its_size_and_channels() {
        let header = probe(&file(ColorType::Rgb8, None)).expect("the file is valid");
        assert_eq!((header.kind, header.width, header.height), (ImageKind::WebP, 4, 2));
        assert_eq!(header.channels, Channels::Rgb);
        assert!(!header.is_animated);

        let header = probe(&file(ColorType::Rgba8, None)).expect("the file is valid");
        assert_eq!(header.channels, Channels::Rgba);
    }

    #[test]
    fn the_orientation_comes_from_exif() {
        let header = probe(&file(ColorType::Rgb8, Some(exif::with_orientation(8)))).expect("the file is valid");
        assert_eq!(header.orientation, Orientation::Rotate270);
        assert_eq!((header.width, header.height), (4, 2));
    }

    #[test]
    fn exif_that_claims_more_than_the_file_is_ignored() {
        let mut data = file(ColorType::Rgb8, Some(exif::with_orientation(8)));
        let at = data.windows(4).position(|name| name == b"EXIF").expect("it has Exif") + 4;
        // Close to 4 GiB, which on web is more than one allocation can be.
        data[at..at + 4].copy_from_slice(&0xFFFF_FFF0_u32.to_le_bytes());
        assert_eq!(probe(&data).expect("the image is fine").orientation, Orientation::Upright);

        // What the probe relies on: the decoder checks the size first, rather than failing as it reads.
        let mut decoder = WebPDecoder::new(Cursor::new(&data[..])).expect("the image is fine");
        decoder.set_memory_limit(data.len());
        assert!(matches!(decoder.exif_metadata(), Err(DecodingError::MemoryLimitExceeded)));
    }

    #[test]
    fn an_animation_is_reported() {
        // A still file's image chunk, which starts after `RIFF`, the size and `WEBP`, makes the only frame.
        let still = file(ColorType::Rgb8, None);
        // The animation flag, then the canvas size, less one, in 24 bits each.
        let extended = [0x02, 0, 0, 0, 3, 0, 0, 1, 0, 0];
        // The frame's position, its size, less one, how long it shows and its flags.
        let frame = [[0, 0, 0, 0, 0, 0, 3, 0, 0, 1, 0, 0, 100, 0, 0, 0].as_slice(), &still[12..]].concat();
        let chunks = [chunk("VP8X", &extended), chunk("ANIM", &[0; 6]), chunk("ANMF", &frame)].concat();
        let data = chunk("RIFF", &[b"WEBP".as_slice(), &chunks].concat());

        let header = probe(&data).expect("the file is valid");
        assert!(header.is_animated);
        assert_eq!((header.width, header.height), (4, 2));
    }

    #[test]
    fn a_still_image_can_be_as_large_as_the_format_holds_but_no_larger() {
        let still = file(ColorType::Rgb8, None);
        // An extended file with no flags, and its width less one in 24 bits.
        let is_valid = |width: u32| {
            let less_one = (width - 1).to_le_bytes();
            let extended = [&[0; 4], &less_one[..3], &[1, 0, 0]].concat();
            let chunks = [b"WEBP".as_slice(), &chunk("VP8X", &extended), &still[12..]].concat();
            probe(&chunk("RIFF", &chunks)).is_ok()
        };
        assert!(is_valid(16384));
        assert!(!is_valid(16385));
    }

    #[test]
    fn a_decode_takes_the_whole_image() {
        // Opaque files are decoded to RGBA before they're RGB.
        for (color, bytes_per_pixel) in [(ColorType::Rgb8, 4 + 3), (ColorType::Rgba8, 4)] {
            let header = probe(&file(color, None)).expect("the file is valid");
            assert_eq!(header.transient_bytes, 4 * 2 * bytes_per_pixel);
        }
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        assert!(matches!(probe(&file(ColorType::Rgb8, None)[..14]), Err(ImageError::Malformed(_))));
    }
}
