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
//! - `eXIf` holds Exif metadata, such as the orientation.
//! - `IDAT` chunks hold the pixels as one zlib stream, and `IEND` ends the file.
//!
//! Everything the probe needs has to come before the first `IDAT`, so it stops there. That's also why
//! reading `IHDR` alone wouldn't do: `tRNS` comes after it. An `eXIf` is allowed after the pixels too, and is
//! missed there.

use std::io::Cursor;

use png::{BitDepth, ColorType, Decoder};

use crate::probe::header::PixelEncoding;

use super::{ChannelOrder, Channels, Encoding, ImageError, ImageHeaderInfo, ImageKind, Orientation, SampleType, exif};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let mut decoder = Decoder::new(Cursor::new(data));
    // Neither is used, and a small file can hold a profile that takes tens of milliseconds to unpack.
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    let reader = decoder.read_info().map_err(|error| ImageError::malformed(error.to_string()))?;
    let info = reader.info();
    if reader.info().palette.as_ref().is_some_and(|palette| palette.len() % 3 != 0) {
        // TODO png 0.18.1 will panic on an invalid PLTE length
        return Err(ImageError::malformed("invalid palette length"));
    }

    let has_trns = info.trns.is_some();
    let channels = match info.color_type {
        ColorType::Grayscale => Channels::new(true, has_trns),
        ColorType::GrayscaleAlpha => Channels::GreyAlpha,
        ColorType::Rgb | ColorType::Indexed => Channels::new(false, has_trns),
        ColorType::Rgba => Channels::Rgba,
    };
    // An indexed image's depth is its indices', and the palette's colours are always 8-bit.
    let depth = if info.color_type == ColorType::Indexed { BitDepth::Eight } else { info.bit_depth };

    Ok(ImageHeaderInfo {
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
        is_premultiplied: false,
        is_animated: info.is_animated(),
        mip_levels: 1,
        mips_halve_depth: false,
        supercompression: None,
    })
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
}
