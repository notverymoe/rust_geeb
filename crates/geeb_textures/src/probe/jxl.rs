//! Probes JPEG XL files.
//!
//! A JPEG XL file comes in two forms:
//!
//! - **A bare codestream,** starting with `FF 0A`: the image and nothing else.
//! - **A container** of boxes, as in MP4, each a big-endian size, a four-letter type and the data. It starts with
//!   a 12-byte signature box and `ftyp`. The codestream is in one `jxlc` box or split over several `jxlp` ones,
//!   among others for metadata, such as `Exif`, which can come before it.
//!
//! The codestream's header is packed into bits rather than bytes. It has the size, the orientation, the bit
//! depth (integers or floats), any animation, the colour encoding, and the extra channels, which is where alpha
//! is. Alpha can be premultiplied, and the header says so.
//!
//! The decoder is fed the whole file, and stops at the end of the header. It gives the size with the orientation
//! already applied, as it does the pixels.

use jxl::api::{Event, ExtraChannel, JxlBitDepth, JxlDecoder, JxlDecoderOptions};

use crate::probe::header::PixelEncoding;

use super::{ChannelOrder, Channels, Encoding, ImageError, ImageHeaderInfo, ImageKind, Orientation, SampleType};

pub(crate) fn probe(mut data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let cut_short = || ImageError::malformed("it ends before its header does");

    let mut decoder = JxlDecoder::new(JxlDecoderOptions::default());
    loop {
        match decoder.process(&mut data, None, None) {
            Ok(Event::BasicInfo) => break,
            Ok(Event::NeedMoreInput { .. } | Event::Complete) => return Err(cut_short()),
            // A container's other boxes.
            Ok(_) => {}
            Err(error) => return Err(ImageError::malformed(error.to_string())),
        }
    }
    let info = decoder.basic_info().ok_or_else(cut_short)?;
    let profile = decoder.embedded_color_profile().ok_or_else(cut_short)?;

    let (sample_type, bits_per_channel) = match info.bit_depth {
        JxlBitDepth::Int { bits_per_sample } => (SampleType::Uint, bits_per_sample),
        JxlBitDepth::Float { bits_per_sample, .. } => (SampleType::Float, bits_per_sample),
    };
    let alpha = info.extra_channels.iter().find(|channel| channel.ec_type == ExtraChannel::Alpha);
    let (width, height) = info.size;

    Ok(ImageHeaderInfo {
        kind: ImageKind::JpegXl,
        width: width as u32,
        height: height as u32,
        depth: 1,
        orientation: Orientation::Upright,
        channels: Channels::new(profile.channels() == 1, alpha.is_some()),
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel: bits_per_channel as u8,
            sample_type,
            channel_order: ChannelOrder::Rgb,
        }),
        is_premultiplied: alpha.is_some_and(|channel| channel.alpha_associated),
        is_animated: info.animation.is_some(),
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 8×8 RGB codestream. There's no encoder to make one with, so this and the next are from the decoder's
    /// own test files.
    const RGB: &[u8] =
        b"\xff\x0a\x01\xc0\x08\x81\x04\x58\0\x89\x1c\x28\x17\x2a\x02\xce\x0f\x91\x33\x54\0\xce\x51\0\0\0\0\0\0\0\0";

    /// A 64×48 RGBA codestream.
    const RGBA: &[u8] =
        b"\xff\x0a\x0b\x0e\x18\x10\x24\x08\x0a\x10\0\x30\0\x89\x52\x56\x0a\x14\x28\x90\x30\x30\x40\x0a\0";

    /// Returns a container box.
    fn container_box(name: &str, data: &[u8]) -> Vec<u8> {
        let size = u32::try_from(data.len() + 8).expect("the box is small");
        [size.to_be_bytes().as_slice(), name.as_bytes(), data].concat()
    }

    #[test]
    fn a_bare_codestream_gives_its_size_and_channels() {
        let header = probe(RGB).expect("the file is valid");
        assert_eq!((header.kind, header.width, header.height), (ImageKind::JpegXl, 8, 8));
        assert_eq!(header.channels, Channels::Rgb);
        assert!(!header.is_premultiplied);
        assert!(matches!(
            header.encoding,
            Encoding::Pixels(PixelEncoding { bits_per_channel: 8, sample_type: SampleType::Uint, .. })
        ));

        let header = probe(RGBA).expect("the file is valid");
        assert_eq!((header.width, header.height, header.channels), (64, 48, Channels::Rgba));
    }

    #[test]
    fn a_container_gives_the_same_header_as_its_codestream() {
        let data = [
            container_box("JXL ", b"\x0d\x0a\x87\x0a"),
            container_box("ftyp", b"jxl \0\0\0\0jxl "),
            container_box("Exif", &[0; 12]),
            container_box("jxlc", RGBA),
        ]
        .concat();
        assert_eq!(probe(&data).expect("the file is valid"), probe(RGBA).expect("the file is valid"));
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        assert!(matches!(probe(&RGB[..3]), Err(ImageError::Malformed(_))));
    }
}
