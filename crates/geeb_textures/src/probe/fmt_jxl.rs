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

use jxl::api::{
    Event, ExtraChannel, JxlBitDepth, JxlColorProfile, JxlDecoder, JxlDecoderOptions, JxlTransferFunction, ProfileLevel,
};

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType,
    TransferFunction,
};

pub(crate) fn probe(mut data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let cut_short = || ImageError::malformed("it ends before its header does");

    let mut decoder = JxlDecoder::new(options());
    loop {
        match decoder.process(&mut data, None, None) {
            Ok(Event::BasicInfo) => break,
            Ok(Event::NeedMoreInput { .. } | Event::Complete) => return Err(cut_short()),
            // A container's other boxes.
            Ok(_) => {}
            Err(error) => return Err(image_error(&error)),
        }
    }
    let info = decoder.basic_info().ok_or_else(cut_short)?;
    let profile = decoder.embedded_color_profile().ok_or_else(cut_short)?;

    if profile.is_cmyk() {
        return Err(ImageError::unsupported("its colour is CMYK"));
    }

    let (sample_type, bits_per_channel) = match info.bit_depth {
        JxlBitDepth::Int { bits_per_sample } => (SampleType::Uint, bits_per_sample),
        JxlBitDepth::Float { bits_per_sample, .. } => (SampleType::Float, bits_per_sample),
    };
    let alpha = info.extra_channels.iter().find(|channel| channel.ec_type == ExtraChannel::Alpha);
    let (width, height) = info.size;
    let channels = Channels::new(profile.channels() == 1, alpha.is_some());
    let pixels = (width as u64).saturating_mul(height as u64);
    // A lossy image's coarse version and settings, which cover all of it. Measured, at about one and a half a pixel.
    let lossy_bytes = if info.uses_original_profile { 0 } else { pixels.saturating_mul(3) / 2 };
    // What `decode::fmt_jxl` asks for, all of it at once.
    let sample_bytes = match (sample_type, bits_per_channel) {
        (SampleType::Uint, ..=8) => 1,
        (SampleType::Uint, ..=16) => 2,
        _ => 4,
    };

    Ok(ImageHeaderInfo {
        kind: ImageKind::JpegXl,
        width: width as u32,
        height: height as u32,
        depth: 1,
        orientation: Orientation::Upright,
        channels,
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel: bits_per_channel as u8,
            sample_type,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: transfer_function(info.uses_original_profile, sample_type, profile),
        is_premultiplied: alpha.is_some_and(|channel| channel.alpha_associated),
        is_animated: info.animation.is_some(),
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
        transient_bytes: pixels.saturating_mul(u64::from(channels.count()) * sample_bytes).saturating_add(lossy_bytes),
    })
}

/// Returns the options both the probe and the decoder need.
pub(crate) fn options() -> JxlDecoderOptions {
    let mut options = JxlDecoderOptions::default();
    // A file can say it needs the format's higher limits, such as for more than four channels besides colour. By
    // default, one that goes over the lower ones is refused even so.
    options.max_profile_level = ProfileLevel::Main10;
    options
}

/// Returns the image's error for one of the decoder's.
pub(crate) fn image_error(error: &jxl::error::Error) -> ImageError {
    ImageError::malformed(error.to_string())
}

/// Returns the transfer function of the colour the decoder gives.
///
/// A file that keeps its `original` values gives them as they are. A lossy one is converted to the profile it names,
/// or if that's an ICC one, to sRGB, or to linear light for floats.
fn transfer_function(
    is_original: bool,
    sample_type: SampleType,
    profile: &JxlColorProfile,
) -> Option<TransferFunction> {
    match profile.transfer_function() {
        Some(JxlTransferFunction::SRGB) => Some(TransferFunction::Srgb),
        Some(JxlTransferFunction::Linear) => Some(TransferFunction::Linear),
        Some(JxlTransferFunction::BT709) => Some(TransferFunction::Bt709),
        Some(JxlTransferFunction::PQ) => Some(TransferFunction::Pq),
        Some(JxlTransferFunction::HLG) => Some(TransferFunction::Hlg),
        Some(JxlTransferFunction::DCI) => Some(TransferFunction::Gamma(2.6)),
        Some(JxlTransferFunction::Gamma(power)) => TransferFunction::from_encoding_gamma(*power),
        None if is_original => None,
        None => Some(match sample_type {
            SampleType::Uint => TransferFunction::Srgb,
            SampleType::Float => TransferFunction::Linear,
        }),
    }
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

    #[test]
    fn the_transfer_function_is_the_one_the_decoder_gives() {
        assert_eq!(probe(RGB).expect("the file is valid").transfer_function, Some(TransferFunction::Srgb));

        let linear = JxlColorProfile::Simple(jxl::api::JxlColorEncoding::linear_srgb(false));
        assert_eq!(transfer_function(true, SampleType::Uint, &linear), Some(TransferFunction::Linear));
        // Only a file that was converted has a known function where its profile isn't one of the simple ones.
        let icc = JxlColorProfile::Icc(Vec::new());
        assert_eq!(transfer_function(true, SampleType::Uint, &icc), None);
        assert_eq!(transfer_function(false, SampleType::Uint, &icc), Some(TransferFunction::Srgb));
        assert_eq!(transfer_function(false, SampleType::Float, &icc), Some(TransferFunction::Linear));
    }
}
