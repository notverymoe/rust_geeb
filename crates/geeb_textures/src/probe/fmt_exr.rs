//! Probes `OpenEXR` files.
//!
//! An `OpenEXR` file is little-endian:
//!
//! - **The magic number** (`76 2F 31 01`), then a version with flags for tiles, deep data and multiple parts.
//! - **A header for each part:** a list of attributes, each a name, a type, a size and the value. The ones that
//!   matter here are `channels`, `dataWindow` (the size) and, for a tiled part, `tiles` (the tile size, and
//!   which smaller levels there are).
//! - **Offset tables,** then the pixels, in blocks of scanlines or in tiles.
//!
//! Channels are named rather than numbered, are stored in alphabetical order, and each has its own type: half
//! float, float or `u32`. By convention colour is `R`, `G` and `B`, grey is `Y` (luminance), and `A` is alpha,
//! which colour is premultiplied by. Everything else is data, such as depth in `Z`, or a layer, named like
//! `Layer.R`. Colour can also be stored as `Y` with half-size chroma in `RY` and `BY`, which isn't supported.
//!
//! The header doesn't say how many mip levels a tiled part has. It says how sizes are rounded, and the count
//! follows from that. Only the first part is probed.

use std::io::Cursor;

use exr::{
    error::Error,
    math::RoundingMode,
    meta::{
        BlockDescription, MetaData,
        attribute::{ChannelDescription, ChannelList, LevelMode, SampleType as ExrSampleType},
        compute_level_count,
        header::Header,
    },
};

use crate::error::ImageError;

use super::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType,
    TransferFunction,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let meta = MetaData::read_from_buffered(Cursor::new(data), false).map_err(image_error)?;
    let header = meta.headers.first().ok_or_else(|| ImageError::malformed("it has no header"))?;

    let (channels, bits_per_channel) = channels(header)?;

    Ok(ImageHeaderInfo {
        kind: ImageKind::OpenExr,
        width: header.layer_size.width() as u32,
        height: header.layer_size.height() as u32,
        depth: 1,
        orientation: Orientation::Upright,
        channels,
        encoding: Encoding::Pixels(PixelEncoding {
            bits_per_channel,
            sample_type: SampleType::Float,
            channel_order: ChannelOrder::Rgb,
        }),
        transfer_function: Some(TransferFunction::Linear),
        is_premultiplied: channels.alpha(),
        is_animated: false,
        mip_levels: mip_levels(header),
        mips_halve_depth: false,
        supercompression: None,
        // Unpacking a block takes a few copies of it.
        transient_bytes: block_bytes(header)
            .saturating_mul(4)
            .max(ImageHeaderInfo::row_bytes(header.layer_size.width() as u32, channels)),
    })
}

/// Returns how large a block is once it's unpacked, with every channel the file has.
fn block_bytes(header: &Header) -> u64 {
    let (width, height) = (header.layer_size.width(), header.layer_size.height());
    let (block_width, block_height) = match header.blocks {
        // Tiles at the edges are cut off there.
        BlockDescription::Tiles(tiles) => (tiles.tile_size.width().min(width), tiles.tile_size.height().min(height)),
        BlockDescription::ScanLines => (width, header.compression.scan_lines_per_block().min(height)),
    };
    [block_width, block_height, header.channels.bytes_per_pixel]
        .into_iter()
        .fold(1, |bytes, part| bytes.saturating_mul(part as u64))
}

/// Returns which colour channels there are, and the bits of the widest.
fn channels(header: &Header) -> Result<(Channels, u8), ImageError> {
    let mut bits_per_channel = 0;
    let (mut r, mut g, mut b, mut a, mut y) = (false, false, false, false, false);

    for channel in &header.channels.list {
        let bits = match channel.sample_type {
            ExrSampleType::F16 => 16,
            ExrSampleType::F32 => 32,
            // Integer channels hold data such as object IDs, which no format here can take.
            ExrSampleType::U32 => continue,
        };
        match channel.name.as_slice() {
            b"R" => r = true,
            b"G" => g = true,
            b"B" => b = true,
            b"A" => a = true,
            b"Y" => y = true,
            b"RY" | b"BY" => {
                return Err(ImageError::unsupported("its colour is stored as luminance and chroma (Y, RY and BY)"));
            }
            _ => continue,
        }
        bits_per_channel = bits_per_channel.max(bits);
    }

    let channels = match (r, g, b) {
        (true, false, false) => Channels::new(true, a),
        (false, false, false) if y => Channels::new(true, a),
        (false, false, false) => {
            let list = &header.channels.list;
            let names: Vec<_> =
                list.iter().map(|channel| format!("{} ({:?})", channel.name, channel.sample_type)).collect();
            return Err(ImageError::unsupported(format!(
                "it has no float channel named R, G, B or Y, only {}",
                names.join(", ")
            )));
        }
        (true, true, false) if !a => Channels::Rg,
        // All three, or a mix that's missing one, which is filled with 0 as it's decoded.
        _ => Channels::new(false, a),
    };
    Ok((channels, bits_per_channel))
}

/// Returns how many of the file's levels fit wgpu's mip chain, which halves both sides and rounds down. It's
/// all of them or only the full-size one.
fn mip_levels(header: &Header) -> u32 {
    let BlockDescription::Tiles(tiles) = header.blocks else {
        return 1;
    };

    let (width, height) = (header.layer_size.width(), header.layer_size.height());
    // Powers of two halve exactly, so the rounding makes no difference to them.
    let rounds_down =
        tiles.rounding_mode == RoundingMode::Down || (width.is_power_of_two() && height.is_power_of_two());

    match tiles.level_mode {
        LevelMode::Singular => 1,
        LevelMode::MipMap if rounds_down => compute_level_count(tiles.rounding_mode, width.max(height)) as u32,
        LevelMode::MipMap => {
            log::warn!("Ignoring an OpenEXR image's mip levels: their sizes are rounded up, but the GPU's round down");
            1
        }
        LevelMode::RipMap => {
            log::warn!("Ignoring an OpenEXR image's extra levels: it's a ripmap, which scales each side separately");
            1
        }
    }
}

/// Returns which of a pixel's samples a channel gives, in an image the probe found to have `channels`, or `None` for
/// one that's skipped.
pub(crate) fn sample_place(channel: &ChannelDescription, all: &ChannelList, channels: Channels) -> Option<usize> {
    let is_float = |channel: &ChannelDescription| channel.sample_type != ExrSampleType::U32;
    let is_grey = matches!(channels, Channels::Grey | Channels::GreyAlpha);
    if !is_float(channel) {
        return None;
    }
    match channel.name.as_slice() {
        b"R" => Some(0),
        // Red alone is taken for grey over luminance.
        b"Y" if is_grey && !all.list.iter().any(|other| other.name.as_slice() == b"R" && is_float(other)) => Some(0),
        b"G" => Some(1),
        b"B" => Some(2),
        b"A" => Some(channels.count() as usize - 1),
        _ => None,
    }
}

/// Returns the image's error for one of the decoder's.
pub(crate) fn image_error(error: Error) -> ImageError {
    match error {
        Error::NotSupported(feature) => ImageError::unsupported(feature),
        Error::Invalid(reason) => ImageError::malformed(reason),
        error => ImageError::malformed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use exr::{
        image::{
            AnyChannel, AnyChannels, Blocks, Encoding as ExrEncoding, FlatSamples, Image, Levels, RipMaps,
            write::WritableImage,
        },
        meta::{attribute::LineOrder, mip_map_levels, rip_map_levels},
        prelude::{Compression, f16},
    };

    use super::*;

    /// Returns `count` half-float samples.
    fn half(count: usize) -> FlatSamples {
        FlatSamples::F16(vec![f16::ONE; count])
    }

    /// Returns the header of a 3×2 file with these channels, one level each.
    fn with_channels(channels: Vec<(&str, FlatSamples)>) -> Result<ImageHeaderInfo, ImageError> {
        let channels = channels.into_iter().map(|(name, samples)| AnyChannel::new(name, samples)).collect();
        let mut file = Cursor::new(Vec::new());
        Image::from_channels((3, 2), AnyChannels::sort(channels))
            .write()
            .non_parallel()
            .to_buffered(&mut file)
            .expect("the image is valid");
        probe(file.get_ref())
    }

    /// Returns the header of a file with half-float channels of these names.
    fn with_names(names: &[&str]) -> Result<ImageHeaderInfo, ImageError> {
        with_channels(names.iter().map(|&name| (name, half(6))).collect())
    }

    /// Returns how many levels a tiled grey file is reported to have.
    fn levels(size: (usize, usize), levels: Levels<FlatSamples>) -> u32 {
        let encoding = ExrEncoding {
            compression: Compression::Uncompressed,
            blocks: Blocks::Tiles((4, 4).into()),
            line_order: LineOrder::Increasing,
        };
        let channels = AnyChannels::sort([AnyChannel::new("Y", levels)].into_iter().collect());
        let mut file = Cursor::new(Vec::new());
        Image::from_encoded_channels(size, encoding, channels)
            .write()
            .non_parallel()
            .to_buffered(&mut file)
            .expect("the image is valid");
        probe(file.get_ref()).expect("the file is valid").mip_levels
    }

    /// Returns a whole mip chain for `size`.
    fn mips(size: (usize, usize), rounding_mode: RoundingMode) -> Levels<FlatSamples> {
        let level_data = mip_map_levels(rounding_mode, size.into()).map(|(_, size)| half(size.area())).collect();
        Levels::Mip { rounding_mode, level_data }
    }

    #[test]
    fn channels_are_known_by_name() {
        let header = with_names(&["R", "G", "B", "A"]).expect("the file is valid");
        assert_eq!((header.kind, header.width, header.height), (ImageKind::OpenExr, 3, 2));

        for (names, channels) in [
            (["R", "G", "B", "A"].as_slice(), Channels::Rgba),
            (&["R", "G", "B"], Channels::Rgb),
            (&["R", "G"], Channels::Rg),
            // There's no RG with alpha, so it's RGB with no blue.
            (&["R", "G", "A"], Channels::Rgba),
            (&["R"], Channels::Grey),
            (&["Y"], Channels::Grey),
            (&["Y", "A"], Channels::GreyAlpha),
            // Missing colour is filled in, and other channels are skipped.
            (&["R", "B"], Channels::Rgb),
            (&["R", "G", "B", "Z", "Layer.A"], Channels::Rgb),
        ] {
            let header = with_names(names).expect("the file is valid");
            assert_eq!(header.channels, channels, "{names:?}");
            assert_eq!(header.is_premultiplied, names.contains(&"A"), "{names:?}");
        }
    }

    #[test]
    fn a_decode_takes_a_block_with_every_channel_in_it() {
        // A tile that's cut off at the image's 3 by 2, with a channel that's skipped as well.
        let header = with_channels(vec![("R", half(6)), ("Z", FlatSamples::F32(vec![1.0; 6]))]);
        assert_eq!(header.expect("the file is valid").transient_bytes, 3 * 2 * (2 + 4) * 4);
    }

    #[test]
    fn files_without_float_colour_are_unsupported() {
        for names in [["Z"].as_slice(), &["A"], &["Layer.R"], &["Y", "RY", "BY"]] {
            assert!(matches!(with_names(names), Err(ImageError::Unsupported(_))), "{names:?}");
        }
        let integers = with_channels(vec![("R", FlatSamples::U32(vec![1; 6]))]);
        assert!(matches!(integers, Err(ImageError::Unsupported(_))));
    }

    #[test]
    fn only_colour_channels_count_towards_the_depth() {
        let bits = |channels| match with_channels(channels).expect("the file is valid").encoding {
            Encoding::Pixels(PixelEncoding { bits_per_channel, .. }) => bits_per_channel,
            Encoding::Basis(_) => panic!("an OpenEXR file holds pixels"),
        };
        let float = || FlatSamples::F32(vec![1.0; 6]);
        assert_eq!(bits(vec![("R", half(6)), ("Z", float())]), 16);
        assert_eq!(bits(vec![("R", half(6)), ("G", float())]), 32);
        assert_eq!(bits(vec![("R", half(6)), ("ID", FlatSamples::U32(vec![1; 6]))]), 16);
    }

    #[test]
    fn mip_levels_count_only_where_they_fit_wgpus_chain() {
        assert_eq!(levels((16, 8), Levels::Singular(half(128))), 1);
        assert_eq!(levels((16, 8), mips((16, 8), RoundingMode::Down)), 5);
        assert_eq!(levels((5, 3), mips((5, 3), RoundingMode::Down)), 3);

        // Rounding up only matters to sides that aren't powers of two.
        assert_eq!(levels((16, 8), mips((16, 8), RoundingMode::Up)), 5);
        assert_eq!(levels((16, 3), mips((16, 3), RoundingMode::Up)), 1);

        let map_data = rip_map_levels(RoundingMode::Down, (16, 8).into()).map(|(_, size)| half(size.area())).collect();
        let level_data = RipMaps { map_data, level_count: (5, 4).into() };
        assert_eq!(levels((16, 8), Levels::Rip { rounding_mode: RoundingMode::Down, level_data }), 1);
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        assert!(matches!(probe(b"\x76\x2f\x31\x01\x02\0\0\0chan"), Err(ImageError::Malformed(_))));
    }
}
