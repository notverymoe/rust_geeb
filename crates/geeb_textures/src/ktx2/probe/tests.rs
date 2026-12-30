use super::*;
use crate::ktx2::testing::{ETC1S, File, RGBA8};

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
        (70, 16, SampleType::Uint, ChannelOrder::Rgb, Channels::Grey),
        (77, 16, SampleType::Uint, ChannelOrder::Rgb, Channels::Rg),
        (84, 16, SampleType::Uint, ChannelOrder::Rgb, Channels::Rgb),
        (91, 16, SampleType::Uint, ChannelOrder::Rgb, Channels::Rgba),
        (76, 16, SampleType::Float, ChannelOrder::Rgb, Channels::Grey),
        (83, 16, SampleType::Float, ChannelOrder::Rgb, Channels::Rg),
        (90, 16, SampleType::Float, ChannelOrder::Rgb, Channels::Rgb),
        (97, 16, SampleType::Float, ChannelOrder::Rgb, Channels::Rgba),
        (100, 32, SampleType::Float, ChannelOrder::Rgb, Channels::Grey),
        (103, 32, SampleType::Float, ChannelOrder::Rgb, Channels::Rg),
        (106, 32, SampleType::Float, ChannelOrder::Rgb, Channels::Rgb),
        (109, 32, SampleType::Float, ChannelOrder::Rgb, Channels::Rgba),
    ] {
        let pixel_bytes = channels.count() * u32::from(bits_per_channel / 8);
        let header = File { format, pixel_bytes, ..RGBA8 }.header();
        let encoding = Encoding::Pixels(PixelEncoding { bits_per_channel, sample_type, channel_order });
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
        [(0, Channels::Rgb), (3, Channels::Rgba), (4, Channels::Grey), (5, Channels::Rg), (6, Channels::Rgb)]
    {
        let header = File { labels: &[label], ..uastc }.header();
        assert_eq!((header.encoding, header.channels), (Encoding::Basis(BasisKind::Uastc), channels), "{label}");
        assert_eq!(header.supercompression, Some(Supercompression::Zstd));
    }

    let hdr = File { format: 1_000_066_000, color_model: 167, ..uastc }.header();
    assert_eq!((hdr.encoding, hdr.channels), (Encoding::Basis(BasisKind::UastcHdr), Channels::Rgb));
}

#[test]
fn etc1s_is_transcoded_an_image_at_a_time() {
    let bytes = |labels, size, faces| File { size, faces, labels, ..ETC1S }.header().transient_bytes;
    // 5 by 3 blocks, the last of them partial, with a second slice for alpha or the second of two channels.
    assert_eq!(bytes(&[0], [18, 12, 0], 1), 15 * 4);
    assert_eq!(bytes(&[0, 15], [18, 12, 0], 1), 15 * 8);
    assert_eq!(bytes(&[3, 4], [18, 12, 0], 1), 15 * 8);
    // Every face but the first is copied.
    assert_eq!(bytes(&[0], [16, 16, 0], 6), 16 * (4 + 16));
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
fn layers_faces_and_slices_are_all_depth() {
    /// Returns the header's size, depth, and whether its mips halve the depth.
    fn stack(file: &File<'_>) -> (u32, u32, u32, bool) {
        let header = file.header();
        (header.width, header.height, header.depth, header.mips_halve_depth)
    }
    let square = File { size: [8, 8, 0], ..RGBA8 };

    assert_eq!(stack(&RGBA8), (8, 4, 1, false));
    // A 1D texture, an array of one layer, and one of six, which a cubemap is the same as.
    assert_eq!(stack(&File { size: [8, 0, 0], ..RGBA8 }), (8, 1, 1, false));
    assert_eq!(stack(&File { layers: 1, ..RGBA8 }), (8, 4, 1, false));
    assert_eq!(stack(&File { layers: 6, ..square }), (8, 8, 6, false));
    assert_eq!(stack(&File { faces: 6, ..square }), (8, 8, 6, false));
    assert_eq!(stack(&File { layers: 2, faces: 6, ..square }), (8, 8, 12, false));
    // Only a 3D texture's depth halves.
    assert_eq!(stack(&File { size: [8, 8, 6], ..RGBA8 }), (8, 8, 6, true));
    // Basis files stack the same way.
    assert_eq!(stack(&File { size: [8, 8, 0], faces: 6, ..ETC1S }), (8, 8, 6, false));
    assert_eq!(stack(&File { size: [8, 8, 0], layers: 2, faces: 6, ..ETC1S }), (8, 8, 12, false));
}

#[test]
fn stacks_that_make_no_sense_are_rejected() {
    let square = File { size: [8, 8, 0], ..RGBA8 };
    assert!(File { faces: 6, ..RGBA8 }.is_malformed());
    assert!(File { faces: 3, ..square }.is_malformed());
    assert!(File { faces: 6, layers: u32::MAX, ..square }.is_malformed());
    assert!(File { size: [8, 8, 2], layers: 2, ..RGBA8 }.is_unsupported());
    assert!(File { size: [8, 8, 2], faces: 6, ..RGBA8 }.is_unsupported());
}

#[test]
fn basis_files_are_never_3d() {
    assert!(File { size: [8, 8, 6], ..ETC1S }.is_unsupported());
}

#[test]
fn the_mip_count_is_the_files_but_at_least_one_and_no_more_than_fit() {
    for (levels, expected) in [(0, 1), (1, 1), (2, 2), (4, 4)] {
        assert_eq!(File { levels, ..RGBA8 }.header().mip_levels, expected);
    }
    assert!(File { levels: 5, ..RGBA8 }.is_malformed());
    // A 3D texture's depth can be its longest side.
    assert_eq!(File { size: [8, 4, 16], levels: 5, ..RGBA8 }.header().mip_levels, 5);
}

#[test]
fn every_levels_size_has_to_match_its_format_and_dimensions() {
    let square = File { size: [8, 8, 0], levels: 4, ..RGBA8 };
    for file in [
        File { levels: 4, ..RGBA8 },
        // Three bytes a pixel, with odd sides that round down and no padding.
        File { format: 23, pixel_bytes: 3, size: [7, 5, 0], levels: 3, ..RGBA8 },
        File { layers: 3, ..square },
        File { faces: 6, ..square },
        // Halves its depth as well.
        File { size: [8, 8, 5], levels: 4, ..RGBA8 },
        // Only the size once unpacked is known.
        File { scheme: 2, ..square },
        // Blocks round up.
        File { format: 0, color_model: 166, labels: &[0], levels: 3, ..RGBA8 },
    ] {
        let levels = file.levels;
        assert_eq!(file.header().mip_levels, levels);
        for level in 0..levels {
            assert!(File { short_level: Some(level), ..file }.is_malformed(), "level {level} of {levels}");
        }
    }
    // ETC1S doesn't say how large its levels are.
    assert_eq!(File { levels: 4, short_level: Some(0), ..ETC1S }.header().mip_levels, 4);
}

#[test]
fn premultiplied_alpha_is_reported_only_with_alpha() {
    assert!(!RGBA8.header().is_premultiplied);
    assert!(File { is_premultiplied: true, ..RGBA8 }.header().is_premultiplied);
    assert!(!File { is_premultiplied: true, format: 23, pixel_bytes: 3, ..RGBA8 }.header().is_premultiplied);
}

#[test]
fn a_swizzle_marks_two_channels_as_grey_and_alpha() {
    let two_channels = |swizzle| {
        File { format: 16, pixel_bytes: 2, key_values: &[("KTXswizzle", swizzle)], ..RGBA8 }.header().channels
    };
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
fn layers_are_an_animation_only_if_a_key_says_so() {
    let layers = File { layers: 3, ..RGBA8 };
    assert!(!layers.header().is_animated);
    assert!(File { key_values: &[("KTXanimData", "")], ..layers }.header().is_animated);

    let video = include_bytes!("../../../test_data/basis/reject-video.ktx2");
    assert!(probe(video).expect("the file is valid").is_animated);
    let array = include_bytes!("../../../test_data/basis/etc1s-array.ktx2");
    assert!(!probe(array).expect("the file is valid").is_animated);
}

#[test]
fn a_file_cut_short_in_its_header_is_malformed() {
    assert!(matches!(probe(&RGBA8.bytes()[..90]), Err(ImageError::Malformed(_))));
}

#[test]
fn a_block_side_that_would_overflow_is_malformed() {
    let file = RGBA8.bytes();
    let start = u32::from_le_bytes(*file[48..].first_chunk().expect("it's a whole header")) as usize;
    // After the descriptors' length, and this one's header and colour model.
    for side in start + 16..start + 20 {
        let mut file = file.clone();
        file[side] = 255;
        assert!(matches!(probe(&file), Err(ImageError::Malformed(_))), "{side}");
    }
    // The next byte is the size of a plane, which can be anything.
    let mut file = file;
    file[start + 20] = 255;
    assert!(probe(&file).is_ok());

    // Damaged lengths are left for the reader to find.
    for (field, value) in [(48, u32::MAX), (52, u32::MAX), (52, 0), (52, 5)] {
        let mut file = RGBA8.bytes();
        file[field..field + 4].copy_from_slice(&value.to_le_bytes());
        assert!(matches!(probe(&file), Err(ImageError::Malformed(_))), "{field}: {value}");
    }
}

#[test]
fn basis_blocks_are_counted_in_both_directions() {
    let bytes = |size| level_bytes(size, Encoding::Basis(BasisKind::Uastc), Channels::Rgb);
    assert_eq!(bytes([8, 12, 1]), Some(2 * 3 * 16));
    // Rounded up to whole blocks, for each of the layers.
    assert_eq!(bytes([9, 13, 5]), Some(3 * 4 * 5 * 16));
}

#[test]
fn the_transfer_function_comes_from_the_descriptor() {
    for (transfer, expected) in [
        (1, Some(TransferFunction::Linear)),
        (2, Some(TransferFunction::Srgb)),
        (3, Some(TransferFunction::Bt709)),
        (7, Some(TransferFunction::Gamma(2.4))),
        (8, Some(TransferFunction::Hlg)),
        (10, Some(TransferFunction::Pq)),
        (12, Some(TransferFunction::Gamma(2.6))),
        (0, None),
        (17, None),
    ] {
        assert_eq!(File { transfer, ..RGBA8 }.header().transfer_function, expected, "{transfer}");
    }
}

#[test]
fn a_zstandard_window_counts_up_to_the_levels_size() {
    let transient_bytes = |window: u8, side: u32| {
        // The magic number, no flags, and the window's exponent. The data after it isn't read.
        let frame = vec![0x28, 0xB5, 0x2F, 0xFD, 0, window << 3, 0, 0];
        let file = File { scheme: 2, size: [side, side, 0], ..RGBA8 };
        probe(&file.with_levels(&[frame])).expect("the file is valid").transient_bytes
    };
    let row = |side: u64| side * 4 * 4;
    // 8 MiB of a 64 MiB level, held in one and a half times as much while it grows.
    assert_eq!(transient_bytes(13, 4096), row(4096) + (12 << 20));
    // 128 MiB of a level that's only 1 MiB.
    assert_eq!(transient_bytes(17, 512), row(512) + (1 << 20) * 3 / 2);
}

#[test]
fn a_key_value_entry_past_its_section_is_malformed() {
    let file = File { key_values: &[("KTXwriter", "a test"), ("KTXorientation", "ru")], ..RGBA8 }.bytes();
    assert_eq!(probe(&file).expect("the file is valid").orientation, Orientation::FlipY);
    let start = u32::from_le_bytes(*file[56..].first_chunk().expect("it has an index")) as usize;

    // Rounding the last three up to 4 bytes wraps round on web, where `ktx2` would then never finish.
    for length in [1000, 0xFFFF_FFF9, 0xFFFF_FFFB, u32::MAX] {
        let mut file = file.clone();
        file[start..start + 4].copy_from_slice(&u32::to_le_bytes(length));
        assert!(matches!(probe(&file), Err(ImageError::Malformed(_))), "{length:#x}");
    }
}
