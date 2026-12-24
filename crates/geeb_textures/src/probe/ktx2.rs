//! Probes KTX2 files.
//!
//! A KTX2 file is little-endian, and nearly everything the probe needs is at fixed places at the start:
//!
//! - **The identifier,** 12 bytes: `AB`, `KTX 20`, then `BB 0D 0A 1A 0A`.
//! - **The header:** the Vulkan format, the width, height and depth, the number of layers, faces and levels, and
//!   the supercompression scheme. A height, depth or layer count of 0 means the texture doesn't have that
//!   dimension, and a level count of 0 asks the loader to generate mips.
//! - **The index:** where the three sections below are, and then each level, largest first.
//! - **The data format descriptor (DFD)** describes the pixels again in more detail: the colour model, whether
//!   alpha is premultiplied, and a sample for each channel, with a label.
//! - **Key/value data,** such as the tool that wrote the file. `KTXswizzle` says how to read the channels:
//!   `rrrg` marks two channels as grey and alpha. `KTXorientation` says which way the first pixel's row and
//!   column run: `rd` (right and down, the default), or `ru` for a file stored bottom row first.
//! - **Supercompression global data,** which only ETC1S uses.
//! - **The levels,** smallest first. A cubemap's six faces sit one after another within each level.
//!
//! There are three kinds of contents, and the probe takes the first two:
//!
//! - **Plain pixels,** in an uncompressed Vulkan format.
//! - **Basis Universal,** which is transcoded to whichever compressed format the GPU has. ETC1S and UASTC files
//!   leave the Vulkan format undefined and are known by the DFD's colour model. UASTC HDR is also valid ASTC
//!   HDR, so it carries that format, and only the colour model tells the two apart.
//! - **A GPU's own compressed format,** such as BC7.
//!
//! Supercompression is on top of any of these: each level can be packed with Zstandard or zlib. ETC1S always
//! uses its own scheme, `BasisLZ`.

use ktx2::{
    ColorModel, Format as KtxFormat, Reader, SupercompressionScheme,
    dfd::{Basic, Block, DataFormatFlags},
};

use super::{
    BasisKind, ChannelOrder, Channels, Encoding, ImageError, ImageHeaderInfo, ImageKind, Orientation, SampleType,
    Supercompression,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let reader = Reader::new(data).map_err(|error| ImageError::malformed(error.to_string()))?;
    let header = reader.header();
    let descriptor = reader.dfd_blocks().iter().find_map(|block| match block {
        Block::Basic(descriptor) => Some(descriptor),
        Block::Unknown { .. } => None,
    });

    let (encoding, mut channels) = descriptor
        .and_then(|descriptor| probe_basis(header.format, descriptor))
        .or_else(|| probe_pixels(header.format?))
        .ok_or_else(|| {
            let color_model = descriptor.and_then(|descriptor| descriptor.color_model);
            ImageError::unsupported(match (header.format, color_model) {
                (Some(format), _) => format!("it's stored as {format:?}"),
                (None, Some(model)) => format!("it names no format, and its colour model is {model:?}"),
                (None, None) => "it names no format or colour model".to_owned(),
            })
        })?;
    // Two channels are taken as data unless the file says otherwise.
    if channels == Channels::Rg && matches!(encoding, Encoding::Pixels { .. }) && is_grey_alpha(&reader) {
        channels = Channels::GreyAlpha;
    }

    let supercompression = match header.supercompression_scheme {
        None => None,
        Some(SupercompressionScheme::Zstandard) => Some(Supercompression::Zstd),
        Some(SupercompressionScheme::ZLIB) => Some(Supercompression::Zlib),
        // Every ETC1S file uses this one, and transcoding undoes it.
        Some(SupercompressionScheme::BasisLZ) if encoding == Encoding::Basis(BasisKind::Etc1s) => None,
        Some(scheme) => return Err(ImageError::unsupported(format!("its levels are packed with {scheme:?}"))),
    };

    if header.layer_count > 1 {
        return Err(ImageError::unsupported(format!("it's an array of {} layers", header.layer_count)));
    }
    if header.pixel_depth > 0 {
        return Err(ImageError::unsupported("it's a 3D texture"));
    }

    let width = header.pixel_width;
    // A 1D texture's height is 0.
    let height = header.pixel_height.max(1);

    let is_cubemap = match header.face_count {
        1 => false,
        6 if width == height => true,
        6 => return Err(ImageError::malformed(format!("it's a cubemap, but its faces are {width}×{height}"))),
        faces => return Err(ImageError::malformed(format!("it has {faces} faces, rather than 1 or 6"))),
    };

    // 0 asks for mips to be generated, which is the cart's decision. The file holds one level then.
    let mip_levels = header.level_count.max(1);
    let most_levels = width.max(height).ilog2() + 1;
    if mip_levels > most_levels {
        return Err(ImageError::malformed(format!(
            "it has {mip_levels} mip levels, but {width}×{height} has at most {most_levels}"
        )));
    }

    Ok(ImageHeaderInfo {
        kind: ImageKind::Ktx2,
        width,
        height,
        orientation: orientation(&reader),
        channels,
        encoding,
        is_premultiplied: channels.alpha()
            && descriptor.is_some_and(|descriptor| descriptor.flags.contains(DataFormatFlags::ALPHA_PREMULTIPLIED)),
        is_animated: false,
        is_cubemap: Some(is_cubemap),
        mip_levels,
        supercompression,
    })
}

/// Returns the orientation the file gives, or upright if it gives none.
fn orientation<Data: AsRef<[u8]>>(reader: &Reader<Data>) -> Orientation {
    let value = reader.key_value_data().find_map(|(key, value)| (key == "KTXorientation").then_some(value));
    match value {
        Some([b'l', b'u', ..]) => Orientation::Rotate180,
        Some([b'l', ..]) => Orientation::FlipX,
        Some([_, b'u', ..]) => Orientation::FlipY,
        _ => Orientation::Upright,
    }
}

/// Returns whether the file says its two channels are grey and alpha.
fn is_grey_alpha<Data: AsRef<[u8]>>(reader: &Reader<Data>) -> bool {
    reader.key_value_data().any(|(key, value)| key == "KTXswizzle" && value.starts_with(b"rrrg"))
}

/// Returns an uncompressed format's layout, or `None` if it's compressed or not one that can be converted.
fn probe_pixels(format: KtxFormat) -> Option<(Encoding, Channels)> {
    let (bits_per_channel, sample_type, channels) = match format {
        KtxFormat::R8_UNORM | KtxFormat::R8_SRGB => (8, SampleType::Uint, Channels::Grey),
        KtxFormat::R8G8_UNORM | KtxFormat::R8G8_SRGB => (8, SampleType::Uint, Channels::Rg),
        KtxFormat::R8G8B8_UNORM | KtxFormat::R8G8B8_SRGB | KtxFormat::B8G8R8_UNORM | KtxFormat::B8G8R8_SRGB => {
            (8, SampleType::Uint, Channels::Rgb)
        }
        KtxFormat::R8G8B8A8_UNORM | KtxFormat::R8G8B8A8_SRGB | KtxFormat::B8G8R8A8_UNORM | KtxFormat::B8G8R8A8_SRGB => {
            (8, SampleType::Uint, Channels::Rgba)
        }

        KtxFormat::R16_UNORM => (16, SampleType::Uint, Channels::Grey),
        KtxFormat::R16G16_UNORM => (16, SampleType::Uint, Channels::Rg),
        KtxFormat::R16G16B16_UNORM => (16, SampleType::Uint, Channels::Rgb),
        KtxFormat::R16G16B16A16_UNORM => (16, SampleType::Uint, Channels::Rgba),

        KtxFormat::R16_SFLOAT => (16, SampleType::Float, Channels::Grey),
        KtxFormat::R16G16_SFLOAT => (16, SampleType::Float, Channels::Rg),
        KtxFormat::R16G16B16_SFLOAT => (16, SampleType::Float, Channels::Rgb),
        KtxFormat::R16G16B16A16_SFLOAT => (16, SampleType::Float, Channels::Rgba),

        KtxFormat::R32_SFLOAT => (32, SampleType::Float, Channels::Grey),
        KtxFormat::R32G32_SFLOAT => (32, SampleType::Float, Channels::Rg),
        KtxFormat::R32G32B32_SFLOAT => (32, SampleType::Float, Channels::Rgb),
        KtxFormat::R32G32B32A32_SFLOAT => (32, SampleType::Float, Channels::Rgba),

        _ => return None,
    };

    let channel_order = match format {
        KtxFormat::B8G8R8_UNORM | KtxFormat::B8G8R8_SRGB | KtxFormat::B8G8R8A8_UNORM | KtxFormat::B8G8R8A8_SRGB => {
            ChannelOrder::Bgr
        }
        _ => ChannelOrder::Rgb,
    };

    Some((Encoding::Pixels { bits_per_channel, sample_type, channel_order }, channels))
}

/// Returns which kind of Basis file this is and its channels, or `None` if it isn't one.
fn probe_basis(format: Option<KtxFormat>, descriptor: &Basic) -> Option<(Encoding, Channels)> {
    /// UASTC HDR's 4x4 colour model, which `ktx2` has no name for.
    const UASTC_HDR_4X4: u8 = 167;

    let color_model = descriptor.color_model?;
    let mut labels = descriptor.sample_information.iter().map(|sample| sample.channel_type);
    // ETC1S has a sample for each of its one or two slices, and the others have a single one.
    let labels = (labels.next()?, labels.next());

    // The labels are the Khronos Data Format specification's, and differ between the two models.
    let (kind, channels) = match (color_model, format) {
        (ColorModel::ETC1S, None) => (
            BasisKind::Etc1s,
            match labels {
                (0, None) => Channels::Rgb,
                (0, Some(15)) => Channels::Rgba,
                (3, None) => Channels::Grey,
                (3, Some(15)) => Channels::GreyAlpha,
                (3, Some(4)) => Channels::Rg,
                _ => return None,
            },
        ),
        (ColorModel::UASTC, None) => (
            BasisKind::Uastc,
            match labels.0 {
                0 => Channels::Rgb,
                3 => Channels::Rgba,
                4 => Channels::Grey,
                // The first keeps G in alpha, where it's compressed separately from R.
                5 | 6 => Channels::Rg,
                _ => return None,
            },
        ),
        // These are also valid ASTC HDR files, so they carry its format. They never have alpha.
        (model, Some(KtxFormat::ASTC_4x4_SFLOAT_BLOCK)) if model.value() == UASTC_HDR_4X4 => {
            (BasisKind::UastcHdr, Channels::Rgb)
        }
        _ => return None,
    };

    Some((Encoding::Basis(kind), channels))
}

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests {
    use super::{
        testing::{ETC1S, File, RGBA8},
        *,
    };

    impl File<'_> {
        /// Probes the file, which has to be one that's supported.
        fn header(&self) -> ImageHeaderInfo {
            probe(&self.bytes()).expect("the file is valid and supported")
        }

        /// Returns whether the file is unsupported, rather than valid or malformed.
        fn is_unsupported(&self) -> bool {
            matches!(probe(&self.bytes()), Err(ImageError::Unsupported(_)))
        }

        /// Returns whether the file is malformed.
        fn is_malformed(&self) -> bool {
            matches!(probe(&self.bytes()), Err(ImageError::Malformed(_)))
        }
    }

    #[test]
    fn plain_formats_give_their_layout() {
        let header = RGBA8.header();
        assert_eq!((header.kind, header.width, header.height), (ImageKind::Ktx2, 8, 4));

        for (format, bits_per_channel, sample_type, channel_order, channels) in [
            (9, 8, SampleType::Uint, ChannelOrder::Rgb, Channels::Grey),
            (16, 8, SampleType::Uint, ChannelOrder::Rgb, Channels::Rg),
            (30, 8, SampleType::Uint, ChannelOrder::Bgr, Channels::Rgb),
            (43, 8, SampleType::Uint, ChannelOrder::Rgb, Channels::Rgba),
            (50, 8, SampleType::Uint, ChannelOrder::Bgr, Channels::Rgba),
            (91, 16, SampleType::Uint, ChannelOrder::Rgb, Channels::Rgba),
            (97, 16, SampleType::Float, ChannelOrder::Rgb, Channels::Rgba),
            (106, 32, SampleType::Float, ChannelOrder::Rgb, Channels::Rgb),
        ] {
            let header = File { format, ..RGBA8 }.header();
            let encoding = Encoding::Pixels { bits_per_channel, sample_type, channel_order };
            assert_eq!((header.encoding, header.channels), (encoding, channels), "format {format}");
        }
    }

    #[test]
    fn integer_and_compressed_formats_are_unsupported() {
        // R8G8B8A8_UINT, BC7, and ASTC HDR that isn't Basis.
        assert!(File { format: 41, ..RGBA8 }.is_unsupported());
        assert!(File { format: 145, color_model: 134, ..RGBA8 }.is_unsupported());
        assert!(File { format: 1_000_066_000, color_model: 162, ..RGBA8 }.is_unsupported());
    }

    #[test]
    fn basis_files_are_known_by_their_colour_model() {
        for (labels, channels) in [
            ([0].as_slice(), Channels::Rgb),
            (&[0, 15], Channels::Rgba),
            (&[3], Channels::Grey),
            (&[3, 15], Channels::GreyAlpha),
            (&[3, 4], Channels::Rg),
        ] {
            let header = File { labels, ..ETC1S }.header();
            assert_eq!((header.encoding, header.channels), (Encoding::Basis(BasisKind::Etc1s), channels), "{labels:?}");
            assert_eq!(header.supercompression, None);
        }

        let uastc = File { scheme: 2, color_model: 166, ..ETC1S };
        for (label, channels) in
            [(0, Channels::Rgb), (3, Channels::Rgba), (4, Channels::Grey), (5, Channels::Rg), (6, Channels::Rg)]
        {
            let header = File { labels: &[label], ..uastc }.header();
            assert_eq!((header.encoding, header.channels), (Encoding::Basis(BasisKind::Uastc), channels), "{label}");
            assert_eq!(header.supercompression, Some(Supercompression::Zstd));
        }

        let hdr = File { format: 1_000_066_000, color_model: 167, ..uastc }.header();
        assert_eq!((hdr.encoding, hdr.channels), (Encoding::Basis(BasisKind::UastcHdr), Channels::Rgb));
    }

    #[test]
    fn zstandard_and_zlib_are_reported_and_other_schemes_unsupported() {
        assert_eq!(RGBA8.header().supercompression, None);
        assert_eq!(File { scheme: 2, ..RGBA8 }.header().supercompression, Some(Supercompression::Zstd));
        assert_eq!(File { scheme: 3, ..RGBA8 }.header().supercompression, Some(Supercompression::Zlib));
        // BasisLZ on plain pixels, and a vendor's own.
        assert!(File { scheme: 1, ..RGBA8 }.is_unsupported());
        assert!(File { scheme: 0x10001, ..RGBA8 }.is_unsupported());
    }

    #[test]
    fn a_cubemap_has_six_square_faces() {
        assert_eq!(RGBA8.header().is_cubemap, Some(false));
        let cube = File { size: [8, 8, 0], faces: 6, ..RGBA8 };
        let header = cube.header();
        assert_eq!((header.is_cubemap, header.width, header.height), (Some(true), 8, 8));
        assert_eq!(File { size: [8, 8, 0], faces: 6, ..ETC1S }.header().is_cubemap, Some(true));

        assert!(File { faces: 6, ..RGBA8 }.is_malformed());
        assert!(File { faces: 3, ..cube }.is_malformed());
    }

    #[test]
    fn arrays_and_3d_textures_are_unsupported_and_1d_ones_have_one_row() {
        assert!(File { layers: 3, ..RGBA8 }.is_unsupported());
        assert!(File { size: [8, 4, 2], ..RGBA8 }.is_unsupported());
        assert_eq!(File { size: [8, 0, 0], ..RGBA8 }.header().height, 1);
    }

    #[test]
    fn the_mip_count_is_the_files_but_at_least_one_and_no_more_than_fit() {
        for (levels, expected) in [(0, 1), (1, 1), (2, 2), (4, 4)] {
            assert_eq!(File { levels, ..RGBA8 }.header().mip_levels, expected);
        }
        assert!(File { levels: 5, ..RGBA8 }.is_malformed());
    }

    #[test]
    fn premultiplied_alpha_is_reported_only_with_alpha() {
        assert!(!RGBA8.header().is_premultiplied);
        assert!(File { is_premultiplied: true, ..RGBA8 }.header().is_premultiplied);
        assert!(!File { is_premultiplied: true, format: 23, ..RGBA8 }.header().is_premultiplied);
    }

    #[test]
    fn a_swizzle_marks_two_channels_as_grey_and_alpha() {
        let two_channels =
            |swizzle| File { format: 16, key_values: &[("KTXswizzle", swizzle)], ..RGBA8 }.header().channels;
        assert_eq!(two_channels("rrrg"), Channels::GreyAlpha);
        assert_eq!(two_channels("rg01"), Channels::Rg);
    }

    #[test]
    fn the_orientation_comes_from_the_key_value_data() {
        assert_eq!(RGBA8.header().orientation, Orientation::Upright);
        for (value, orientation) in [
            ("rd", Orientation::Upright),
            ("ld", Orientation::FlipX),
            ("ru", Orientation::FlipY),
            ("lu", Orientation::Rotate180),
        ] {
            let key_values = &[("KTXwriter", "a test"), ("KTXorientation", value)];
            assert_eq!(File { key_values, ..RGBA8 }.header().orientation, orientation, "{value}");
        }
    }

    #[test]
    fn a_file_cut_short_in_its_header_is_malformed() {
        assert!(matches!(probe(&RGBA8.bytes()[..90]), Err(ImageError::Malformed(_))));
    }
}
