use super::*;
use crate::{
    error::InvalidRequestReason,
    limits::{CompressionSupport, Limits},
    load::{ImageSource, Target, Tiling},
    probe::TransferFunction,
    testing::{self, UNLIMITED, basis_file, finish},
};

const MOBILE: CompressionSupport = CompressionSupport::ETC2.union(CompressionSupport::ASTC);

const D2: CompressedTarget = CompressedTarget::D2;
const D2_ARRAY: CompressedTarget = CompressedTarget::D2Array;
const CUBEMAP: CompressedTarget = CompressedTarget::Cubemap;

/// Loads a file from memory, for a device with these formats.
fn loaded(
    file: &[u8],
    compressed_formats: CompressionSupport,
    target: CompressedTarget,
    format: CompressedFormat,
) -> Result<TextureLoad, TextureLoadError> {
    let limits = Limits { compressed_formats, ..UNLIMITED };
    run(CompressedLoadDescriptor::new(limits, target, format, ImageSource::Bytes(file)))
}

/// Runs a load to its end.
fn run(descriptor: CompressedLoadDescriptor<'_>) -> Result<TextureLoad, TextureLoadError> {
    finish(load_compressed(None, descriptor))
}

/// Returns why a file is unsupported.
fn unsupported(file: &[u8], target: CompressedTarget) -> UnsupportedReason {
    testing::unsupported(loaded(file, CompressionSupport::BC, target, CompressedFormat::Rgba)).1
}

#[test]
fn files_become_what_basiss_own_tool_makes_of_them() {
    macro_rules! check {
        ($file:literal, $target:expr, $format:ident, $($support:expr => $expected:literal),+) => {$(
            let texture = loaded(basis_file!(concat!($file, ".ktx2")), $support, $target, CompressedFormat::$format)
                .unwrap_or_else(|error| panic!("{} as {}: {error}", $file, $expected));
            let expected = basis_file!(concat!("expected/", $file, ".", $expected));
            // Without printing them.
            assert!(texture.data[..] == *expected, "{} as {}", $file, $expected);
        )+};
    }
    let bc = CompressionSupport::BC;
    check!("etc1s-opaque", D2, Rgba, bc => "bc1", MOBILE => "etc2rgb8");
    check!("etc1s-opaque", D2, RgbaSrgb, bc => "bc1", MOBILE => "etc2rgb8");
    check!("etc1s-opaque", D2, R, bc => "bc4", MOBILE => "eacr11");
    check!("etc1s-alpha", D2, Rgba, bc => "bc3", MOBILE => "etc2rgba8");
    check!("etc1s-normal", D2, Rg, bc => "bc5", MOBILE => "eacrg11");
    check!("etc1s-array", D2_ARRAY, Rgba, bc => "bc1");
    check!("etc1s-cube", CUBEMAP, Rgba, bc => "bc1");
    // Faces are layers too.
    check!("etc1s-cube", D2_ARRAY, Rgba, bc => "bc1");
    check!("etc1s-cube-array", D2_ARRAY, Rgba, bc => "bc1");

    check!("uastc-opaque", D2, Rgba, bc => "bc7", MOBILE => "astc4x4");
    check!("uastc-opaque", D2, RgbaSrgb, bc => "bc7", MOBILE => "astc4x4");
    check!("uastc-opaque", D2, R, bc => "bc4", MOBILE => "eacr11");
    check!("uastc-alpha", D2, Rgba, bc => "bc7", MOBILE => "astc4x4");
    check!("uastc-unpacked", D2, Rgba, bc => "bc7", MOBILE => "astc4x4");
    check!("uastc-normal", D2, Rg, bc => "bc5", MOBILE => "eacrg11");
    check!("uastc-array", D2_ARRAY, Rgba, bc => "bc7");
    check!("uastc-cube", CUBEMAP, Rgba, bc => "bc7");
    check!("uastc-cube", D2_ARRAY, Rgba, bc => "bc7");
    check!("uastc-cube-array", D2_ARRAY, Rgba, bc => "bc7");
    // Several bands.
    check!("uastc-tall", D2, Rgba, bc => "bc7");
    check!("uastc-tall", D2, Rg, bc => "bc5");
    check!("uastc-hdr", D2, Rgba, bc => "bc6h", MOBILE => "rgb9e5");
}

#[test]
fn a_load_describes_its_texture() {
    let file = basis_file!("uastc-cube.ktx2");
    let texture = loaded(file, CompressionSupport::BC, CUBEMAP, CompressedFormat::RgbaSrgb).expect("the file is valid");
    assert_eq!(texture.format, wgpu::TextureFormat::Bc7RgbaUnormSrgb);
    assert_eq!((texture.target, texture.size, texture.mip_levels), (Target::Cubemap, [16, 16, 6], 5));
    assert_eq!((texture.alpha_mode, texture.grid), (AlphaMode::Straight, [1, 1]));

    let file = basis_file!("uastc-array.ktx2");
    let texture = loaded(file, CompressionSupport::BC, D2_ARRAY, CompressedFormat::Rgba).expect("the file is valid");
    assert_eq!((texture.target, texture.size), (Target::D2Array(Tiling::NONE), [16, 16, 3]));
    assert_eq!((texture.mip_levels, texture.grid), (5, [1, 1]));
}

#[test]
fn a_required_alpha_mode_or_transfer_function_has_to_be_the_files() {
    let descriptor = |file| {
        CompressedLoadDescriptor::new(testing::UNLIMITED_BC, D2, CompressedFormat::Rgba, ImageSource::Bytes(file))
    };
    let reason = |descriptor| testing::unsupported(run(descriptor)).1;

    // It's straight, and marked as sRGB.
    let file = basis_file!("uastc-alpha.ktx2");
    let texture = run(descriptor(file).with_alpha_mode(None)).expect("either is accepted");
    assert_eq!(texture.alpha_mode, AlphaMode::Straight);
    assert_eq!(texture.transfer_function, Some(TransferFunction::Srgb));

    let premultiplied = descriptor(file).with_alpha_mode(Some(AlphaMode::Premultiplied));
    assert_eq!(reason(premultiplied), UnsupportedReason::AlphaMode(AlphaMode::Straight));
    let (found, required) = (TransferFunction::Srgb, TransferFunction::Linear);
    let linear = descriptor(file).with_transfer_function(Some(required));
    assert_eq!(reason(linear), UnsupportedReason::TransferFunction { found, required });

    // An opaque file is both. The normal map is marked as linear.
    let opaque = descriptor(basis_file!("uastc-opaque.ktx2")).with_alpha_mode(Some(AlphaMode::Premultiplied));
    assert_eq!(run(opaque).expect("an opaque file is both").alpha_mode, AlphaMode::Premultiplied);
    let normal = descriptor(basis_file!("uastc-normal.ktx2")).with_transfer_function(Some(required));
    assert_eq!(run(normal).expect("it's linear").transfer_function, Some(required));
}

#[test]
fn a_device_without_compressed_formats_is_an_invalid_request() {
    let file = basis_file!("uastc-opaque.ktx2");
    let result = loaded(file, CompressionSupport::empty(), D2, CompressedFormat::Rgba);
    let expected = InvalidRequestReason::NoCompressedFormats;
    assert!(matches!(result, Err(TextureLoadError::InvalidRequest(reason)) if reason == expected));
}

#[test]
fn files_that_cannot_make_the_texture_are_unsupported() {
    // As an array too, where frames and slices could pass for layers.
    for target in [D2, D2_ARRAY, CUBEMAP] {
        assert_eq!(unsupported(basis_file!("reject-video.ktx2"), target), UnsupportedReason::Animated);
        for file in [basis_file!("reject-bottom-up.ktx2"), basis_file!("reject-volume.ktx2")] {
            let reason = unsupported(file, target);
            assert!(matches!(reason, UnsupportedReason::Contents(_)), "{target:?}: {reason}");
        }
    }
}

#[test]
fn a_damaged_file_is_malformed() {
    let is_malformed = |file: &[u8]| {
        let result = loaded(file, CompressionSupport::BC, D2, CompressedFormat::Rgba);
        matches!(result, Err(TextureLoadError::Malformed { .. }))
    };
    assert!(is_malformed(basis_file!("reject-cut-short.ktx2")));

    // The largest level is last in the file, and this breaks its Zstandard frame's magic number.
    let mut file = basis_file!("uastc-alpha.ktx2").to_vec();
    let start = u64::from_le_bytes(file[80..88].try_into().expect("it's 8 bytes")) as usize;
    file[start] ^= 1;
    assert!(is_malformed(&file));

    // ETC1S's global data starts with how many endpoints its codebook has.
    let mut file = basis_file!("etc1s-opaque.ktx2").to_vec();
    let start = u64::from_le_bytes(file[64..72].try_into().expect("it's 8 bytes")) as usize;
    file[start..start + 2].fill(0);
    assert!(is_malformed(&file));
}

#[test]
fn a_load_can_be_sent_to_another_thread() {
    fn check<T: Send>(_: T) {}
    fn load(descriptor: CompressedLoadDescriptor<'_>) {
        check(load_compressed(None, descriptor));
    }
    let _ = load;
}
