//! Probes JPEG files.
//!
//! A JPEG is a list of segments, each a marker (`FF` and a second byte) and, for most, a big-endian length and
//! the data:
//!
//! - `SOI` (`FF D8`) starts the file.
//! - `APP0` to `APP15` hold metadata, such as JFIF, Exif and the Adobe segment that marks CMYK files.
//! - `DQT` and `DHT` are the tables for decoding.
//! - `SOF` is the frame header: the bits per sample, the height and width (16 bits each) and the number of
//!   components. Which `SOF` marker it is says how the image is coded, such as baseline or progressive.
//! - `SOS` starts the pixels, and `EOI` (`FF D9`) ends the file.
//!
//! One component is grey, three are nearly always YCbCr, and four are CMYK; the decoder turns the last two into
//! RGB. JPEG has no alpha.
//!
//! The probe reads up to the first `SOS`. A height of 0 there means a `DNL` segment gives it after the
//! pixels, which only scanners tend to write, and isn't supported. Neither are lossless and 12-bit files.

use zune_jpeg::{
    JpegDecoder,
    errors::DecodeErrors,
    zune_core::{bytestream::ZCursor, options::DecoderOptions},
};

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType, exif,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options());
    decoder.decode_headers().map_err(image_error)?;

    let info = decoder.info().ok_or_else(|| ImageError::malformed("it has no frame header"))?;
    if info.height == 0 {
        return Err(ImageError::unsupported("its height is only given after its pixels"));
    }
    // The decoder reads these headers, but not their pixels, or not by rows.
    if info.sof.is_lossless() {
        return Err(ImageError::unsupported("it's a lossless JPEG"));
    }
    if info.pixel_density != 8 {
        return Err(ImageError::unsupported(format!("it's a {}-bit JPEG", info.pixel_density)));
    }

    let channels = Channels::new(info.components == 1, false);
    let mut transient_bytes = ImageHeaderInfo::row_bytes(info.width.into(), channels);
    // Pixels that depend on more than one scan are kept as coefficients until the last, all of them at once.
    let read = decoder.inner_reader().position().map_or(0, |position| position as usize);
    let is_whole_scan = scan_components(&data[..read.min(data.len())]) == Some(info.components);
    if info.sof.is_progressive() || !is_whole_scan {
        // They're 32-bit in a baseline file. A progressive one's are 16-bit, with a copy to undo a scan that's cut short.
        let coefficient_bytes = 4;
        // There's no layout if its size doesn't even fit a `usize`.
        transient_bytes = decoder
            .raw_output()
            .layout()
            .map_or(u64::MAX, |planes| planes.iter().map(|plane| plane.byte_size as u64 * coefficient_bytes).sum());
    }

    Ok(ImageHeaderInfo {
        kind: ImageKind::Jpeg,
        width: info.width.into(),
        height: info.height.into(),
        depth: 1,
        orientation: info.exif_data.as_deref().map_or(Orientation::Upright, exif::orientation),
        channels,
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel: 8,
            sample_type: SampleType::Uint,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: None,
        is_premultiplied: false,
        is_animated: false,
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
        transient_bytes,
    })
}

/// Returns how many components are in the scan whose header `headers` ends with, or `None` if it doesn't end with one.
fn scan_components(headers: &[u8]) -> Option<u8> {
    // The marker, the length, which counts itself, the number of components, two bytes for each, and three more.
    (1..=4).find(|&count| {
        let start = [0xFF, 0xDA, 0, 6 + 2 * count, count];
        headers.len().checked_sub(8 + 2 * usize::from(count)).is_some_and(|at| headers[at..].starts_with(&start))
    })
}

/// Returns the options both the probe and the decoder need.
pub(crate) fn options() -> DecoderOptions {
    // The most the format can hold, since the load has limits of its own. The decoder's default is 16384.
    DecoderOptions::default().set_max_width(u16::MAX.into()).set_max_height(u16::MAX.into())
}

/// Returns the image's error for one of the decoder's.
pub(crate) fn image_error(error: DecodeErrors) -> ImageError {
    match error {
        DecodeErrors::Unsupported(_) => ImageError::unsupported(error.to_string()),
        error => ImageError::malformed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a segment: its marker, its length, which counts itself, and its data.
    fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
        let length = u16::try_from(data.len() + 2).expect("the segment is small");
        [[0xFF, marker].as_slice(), &length.to_be_bytes(), data].concat()
    }

    /// Returns a baseline JPEG up to the start of its pixels.
    fn file(width: u16, height: u16, components: u8, exif: Option<Vec<u8>>) -> Vec<u8> {
        let exif = exif.map_or_else(Vec::new, |exif| segment(0xE1, &[b"Exif\0\0".as_slice(), &exif].concat()));

        let mut frame = vec![8];
        frame.extend(height.to_be_bytes());
        frame.extend(width.to_be_bytes());
        frame.push(components);
        let mut scan = vec![components];
        for id in 1..=components {
            frame.extend([id, 0x11, 0]);
            scan.extend([id, 0]);
        }
        scan.extend([0, 63, 0]);

        [vec![0xFF, 0xD8], exif, segment(0xC0, &frame), segment(0xDA, &scan)].concat()
    }

    #[test]
    fn the_frame_header_gives_the_size_and_channels() {
        let header = probe(&file(5, 3, 3, None)).expect("the file is valid");
        assert_eq!((header.kind, header.width, header.height), (ImageKind::Jpeg, 5, 3));
        assert_eq!(header.channels, Channels::Rgb);
        assert!(matches!(header.encoding, Encoding::Pixels(PixelEncoding { bits_per_channel: 8, .. })));

        assert_eq!(probe(&file(5, 3, 1, None)).expect("the file is valid").channels, Channels::Grey);
    }

    #[test]
    fn the_formats_largest_size_is_accepted() {
        let header = probe(&file(u16::MAX, u16::MAX, 3, None)).expect("the load's limits are checked later");
        assert_eq!((header.width, header.height), (65535, 65535));
    }

    #[test]
    fn a_decode_takes_a_row_unless_it_needs_every_scan_first() {
        let transient_bytes = |file: &[u8]| probe(file).expect("the file is valid").transient_bytes;
        let baseline = file(64, 32, 3, None);
        assert_eq!(transient_bytes(&baseline), 64 * 3 * 4);
        assert_eq!(transient_bytes(&file(64, 32, 1, None)), 64 * 4);

        let mut progressive = baseline.clone();
        let frame = progressive.windows(2).position(|marker| marker == [0xFF, 0xC0]).expect("it has a frame header");
        progressive[frame + 1] = 0xC2;
        let range = progressive.len() - 3;
        progressive[range..].copy_from_slice(&[0, 0, 0]);
        assert_eq!(transient_bytes(&progressive), 64 * 32 * 3 * 4);

        // A baseline file whose first scan only has one of its three components.
        let scan = baseline.windows(2).position(|marker| marker == [0xFF, 0xDA]).expect("it has a scan");
        let separate = [&baseline[..scan], &segment(0xDA, &[1, 1, 0, 0, 63, 0])].concat();
        assert_eq!(transient_bytes(&separate), 64 * 32 * 3 * 4);
    }

    #[test]
    fn lossless_and_12_bit_files_are_unsupported() {
        let valid = file(5, 3, 1, None);
        let frame = valid.windows(2).position(|marker| marker == [0xFF, 0xC0]).expect("it has a frame header");
        // The marker's second byte is the kind of coding, and the precision follows the segment's length.
        for (kind, bits) in [(0xC3, 8), (0xC1, 12)] {
            let mut file = valid.clone();
            if kind == 0xC3 {
                // A lossless scan gives a way of predicting pixels where others give a range of frequencies.
                let scan = file.len() - 3;
                file[scan..].copy_from_slice(&[1, 0, 0]);
            }
            file[frame + 1] = kind;
            file[frame + 4] = bits;
            assert!(matches!(probe(&file), Err(ImageError::Unsupported(_))), "{kind:X} {bits}");
        }
    }

    #[test]
    fn a_height_given_after_the_pixels_is_unsupported() {
        assert!(matches!(probe(&file(5, 0, 3, None)), Err(ImageError::Unsupported(_))));
    }

    #[test]
    fn the_orientation_comes_from_exif() {
        let header = probe(&file(5, 3, 3, Some(exif::with_orientation(6)))).expect("the file is valid");
        assert_eq!(header.orientation, Orientation::Rotate90);
        assert_eq!((header.width, header.height), (5, 3));
        assert_eq!(probe(&file(5, 3, 3, None)).expect("the file is valid").orientation, Orientation::Upright);
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        assert!(matches!(probe(&file(5, 3, 3, None)[..8]), Err(ImageError::Malformed(_))));
    }
}
