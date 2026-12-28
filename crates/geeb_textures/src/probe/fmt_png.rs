//! Probes PNG files.
//!
//! A PNG is an 8-byte signature and then a list of chunks, each a big-endian length, a four-letter type, the
//! data and a checksum:
//!
//! - `IHDR` comes first: the width and height, the bits per sample, the colour type (grey, grey and alpha,
//!   RGB, RGBA or palette indices) and whether it's interlaced.
//! - `PLTE` is the palette, always 8-bit RGB.
//! - `tRNS` gives alpha to an image whose pixels have none: one transparent colour, or an alpha for each
//!   palette entry.
//! - `acTL` marks an animated PNG.
//! - `cICP`, `sRGB` and `gAMA` say what the colour values stand for, from the most exact to the least.
//! - `eXIf` holds Exif metadata, such as the orientation.
//! - `IDAT` chunks hold the pixels as one zlib stream, and `IEND` ends the file.
//!
//! Everything the probe needs has to come before the first `IDAT`, so it stops there. That's also why
//! reading `IHDR` alone wouldn't do: `tRNS` comes after it. An `eXIf` is allowed after the pixels too, and is
//! missed there.

use std::io::Cursor;

use png::{BitDepth, ColorType, Decoder, DecodingError, Info};

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType,
    TransferFunction, exif,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let mut decoder = Decoder::new(Cursor::new(data));
    // Neither is used, and a small file can hold a profile that takes tens of milliseconds to unpack.
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    let malformed = |error: DecodingError| ImageError::malformed(error.to_string());
    let start = decoder.read_header_info().map_err(malformed)?.clone();
    let reader = match decoder.read_info() {
        Ok(reader) => reader,
        // `png` goes no further than `IHDR` then, but that has the size, so the load's limits can say what's wrong as
        // they do on any other platform.
        Err(DecodingError::LimitsExceeded) if is_over_address_space(&start) => return Ok(header(&start)),
        Err(error) => return Err(malformed(error)),
    };
    let info = reader.info();
    if info.palette.as_ref().is_some_and(|palette| palette.len() % 3 != 0) {
        // TODO png 0.18.1 will panic on an invalid PLTE length
        return Err(ImageError::malformed("invalid palette length"));
    }
    Ok(header(info))
}

/// Returns whether all of an image's pixels are more than an allocation can hold, which is 2 GiB on web. `png` refuses
/// those, even to be read a row at a time.
fn is_over_address_space(info: &Info<'_>) -> bool {
    let row = u64::from(info.width).saturating_mul(info.bits_per_pixel() as u64).div_ceil(8);
    isize::try_from(row.saturating_mul(info.height.into())).is_err()
}

/// Returns what the chunks that were read say about the image.
fn header(info: &Info<'_>) -> ImageHeaderInfo {
    let has_trns = info.trns.is_some();
    let channels = match info.color_type {
        ColorType::Grayscale => Channels::new(true, has_trns),
        ColorType::GrayscaleAlpha => Channels::GreyAlpha,
        ColorType::Rgb | ColorType::Indexed => Channels::new(false, has_trns),
        ColorType::Rgba => Channels::Rgba,
    };
    // An indexed image's depth is its indices', and the palette's colours are always 8-bit.
    let depth = if info.color_type == ColorType::Indexed { BitDepth::Eight } else { info.bit_depth };

    ImageHeaderInfo {
        kind: ImageKind::Png,
        width: info.width,
        height: info.height,
        depth: 1,
        orientation: info.exif_metadata.as_deref().map_or(Orientation::Upright, exif::orientation),
        channels,
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel: depth as u8,
            sample_type: SampleType::Uint,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: transfer_function(info),
        is_premultiplied: false,
        is_animated: info.is_animated(),
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
        transient_bytes: ImageHeaderInfo::row_bytes(info.width, channels),
    }
}

/// Returns the transfer function of the file's colour, from the most exact chunk that gives one.
fn transfer_function(info: &Info<'_>) -> Option<TransferFunction> {
    if let Some(code_points) = info.coding_independent_code_points {
        // The numbers are ITU-T H.273's.
        return match code_points.transfer_function {
            1 | 6 | 14 | 15 => Some(TransferFunction::Bt709),
            4 => Some(TransferFunction::Gamma(2.2)),
            5 => Some(TransferFunction::Gamma(2.8)),
            8 => Some(TransferFunction::Linear),
            13 => Some(TransferFunction::Srgb),
            16 => Some(TransferFunction::Pq),
            18 => Some(TransferFunction::Hlg),
            _ => None,
        };
    }
    if info.srgb.is_some() {
        return Some(TransferFunction::Srgb);
    }
    info.gama_chunk.and_then(|gamma| TransferFunction::from_encoding_gamma(gamma.into_value()))
}

#[cfg(test)]
mod tests {
    use png::{Encoder, Writer};

    use super::*;

    /// Returns a 4×2 PNG, with `set_up` changing its settings and `add_chunks` writing any before its pixels.
    fn file(
        color: ColorType,
        depth: BitDepth,
        set_up: impl FnOnce(&mut Encoder<'_, &mut Vec<u8>>),
        add_chunks: impl FnOnce(&mut Writer<&mut Vec<u8>>),
    ) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = Encoder::new(&mut file, 4, 2);
        encoder.set_color(color);
        encoder.set_depth(depth);
        set_up(&mut encoder);
        let mut writer = encoder.write_header().expect("the settings are valid");
        add_chunks(&mut writer);
        let row = (4 * color.samples() * depth as usize).div_ceil(8);
        writer.write_image_data(&vec![0; row * 2]).expect("the pixels fit");
        writer.finish().expect("the file is written");
        file
    }

    /// Returns the header of a PNG with no optional chunks.
    fn plain(color: ColorType, depth: BitDepth) -> ImageHeaderInfo {
        probe(&file(color, depth, |_| {}, |_| {})).expect("the file is valid")
    }

    /// Returns the bits per channel.
    fn bits(header: &ImageHeaderInfo) -> u8 {
        let Encoding::Pixels(PixelEncoding { bits_per_channel, .. }) = header.encoding else {
            panic!("a PNG holds pixels")
        };
        bits_per_channel
    }

    #[test]
    fn each_colour_type_gives_its_channels_and_depth() {
        let header = plain(ColorType::Rgb, BitDepth::Eight);
        assert_eq!((header.kind, header.width, header.height), (ImageKind::Png, 4, 2));
        assert_eq!((header.channels, bits(&header)), (Channels::Rgb, 8));

        for (color, depth, channels, expected) in [
            (ColorType::Grayscale, BitDepth::One, Channels::Grey, 1),
            (ColorType::Grayscale, BitDepth::Sixteen, Channels::Grey, 16),
            (ColorType::GrayscaleAlpha, BitDepth::Eight, Channels::GreyAlpha, 8),
            (ColorType::Rgba, BitDepth::Sixteen, Channels::Rgba, 16),
        ] {
            let header = plain(color, depth);
            assert_eq!((header.channels, bits(&header)), (channels, expected), "{color:?}");
        }
    }

    #[test]
    fn an_indexed_image_has_its_palettes_depth() {
        let data = file(ColorType::Indexed, BitDepth::Four, |encoder| encoder.set_palette(vec![0; 6]), |_| {});
        let header = probe(&data).expect("the file is valid");
        assert_eq!((header.channels, bits(&header)), (Channels::Rgb, 8));
    }

    #[test]
    fn a_transparency_chunk_gives_alpha() {
        let with_trns = |color, trns: Vec<u8>| {
            let set_up = |encoder: &mut Encoder<'_, &mut Vec<u8>>| {
                encoder.set_palette(vec![0; 6]);
                encoder.set_trns(trns);
            };
            probe(&file(color, BitDepth::Eight, set_up, |_| {})).expect("the file is valid").channels
        };
        assert_eq!(with_trns(ColorType::Indexed, vec![0, 255]), Channels::Rgba);
        assert_eq!(with_trns(ColorType::Rgb, vec![0; 6]), Channels::Rgba);
    }

    #[test]
    fn an_animation_is_reported() {
        let set_up = |encoder: &mut Encoder<'_, &mut Vec<u8>>| encoder.set_animated(1, 0).expect("one frame is enough");
        let data = file(ColorType::Rgb, BitDepth::Eight, set_up, |_| {});
        assert!(probe(&data).expect("the file is valid").is_animated);
        assert!(!plain(ColorType::Rgb, BitDepth::Eight).is_animated);
    }

    #[test]
    fn the_orientation_comes_from_exif() {
        let add_exif = |writer: &mut Writer<&mut Vec<u8>>| {
            writer.write_chunk(png::chunk::eXIf, &exif::with_orientation(6)).expect("the chunk is written");
        };
        let data = file(ColorType::Rgb, BitDepth::Eight, |_| {}, add_exif);
        assert_eq!(probe(&data).expect("the file is valid").orientation, Orientation::Rotate90);
        assert_eq!(plain(ColorType::Rgb, BitDepth::Eight).orientation, Orientation::Upright);
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        let data = file(ColorType::Rgb, BitDepth::Eight, |_| {}, |_| {});
        assert!(matches!(probe(&data[..20]), Err(ImageError::Malformed(_))));
    }

    #[test]
    fn an_image_over_the_address_space_still_has_a_size() {
        // The largest sides a PNG can have, which come to 2^65 bytes, so it's over on every platform.
        let side = i32::MAX as u32;
        let mut data = Vec::new();
        let mut encoder = Encoder::new(&mut data, side, side);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Sixteen);
        drop(encoder.write_header().expect("the settings are valid"));

        let header = probe(&data).expect("its size can be read");
        assert_eq!((header.width, header.height), (side, side));
        assert_eq!((header.channels, bits(&header)), (Channels::Rgba, 16));
    }

    #[test]
    fn the_most_exact_colour_chunk_gives_the_transfer_function() {
        let gamma = |scaled: u32| (png::chunk::gAMA, scaled.to_be_bytes().to_vec());
        let srgb = || (png::chunk::sRGB, vec![0]);
        // BT.2020 primaries, then the transfer function, no matrix, and the full range.
        let code_points = |transfer| (png::chunk::cICP, vec![9, transfer, 0, 1]);
        for (chunks, expected) in [
            (vec![], None),
            (vec![gamma(45455)], Some(TransferFunction::Gamma(2.2))),
            (vec![gamma(100_000)], Some(TransferFunction::Linear)),
            (vec![srgb(), gamma(45455)], Some(TransferFunction::Srgb)),
            (vec![code_points(16), srgb(), gamma(45455)], Some(TransferFunction::Pq)),
            (vec![code_points(1)], Some(TransferFunction::Bt709)),
            (vec![code_points(4)], Some(TransferFunction::Gamma(2.2))),
            (vec![code_points(5)], Some(TransferFunction::Gamma(2.8))),
            (vec![code_points(8)], Some(TransferFunction::Linear)),
            (vec![code_points(13)], Some(TransferFunction::Srgb)),
            (vec![code_points(18)], Some(TransferFunction::Hlg)),
            // Unspecified, which the other chunks can't override.
            (vec![code_points(2), srgb()], None),
        ] {
            let data = file(
                ColorType::Rgb,
                BitDepth::Eight,
                |_| {},
                |writer| {
                    for (kind, data) in &chunks {
                        writer.write_chunk(*kind, data).expect("the chunk is written");
                    }
                },
            );
            assert_eq!(probe(&data).expect("the file is valid").transfer_function, expected, "{chunks:?}");
        }
    }
}
