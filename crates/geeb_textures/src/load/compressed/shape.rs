//! The shape of a compressed texture, and how many bytes its blocks take.

use crate::{
    error::{ImageError, ShapeProblem, TextureLoadError, UnsupportedReason},
    limits::Limits,
    load::{ImageSource, Target, TextureShape},
    probe::ImageHeaderInfo,
};

use super::CompressedTarget;

/// The width and height of a block, which is the same for every compressed format Basis transcodes to.
const BLOCK_SIDE: u32 = 4;

/// Returns the largest of a file's mip levels to make a texture of, where it can have up to `max_side` pixels a side.
///
/// It's the largest that fits, and is a whole number of blocks, as a texture's largest level has to be. If there's none,
/// it's the smallest one that is, or the file's largest, which is then an error of its own.
pub(crate) fn first_level(header: &ImageHeaderInfo, max_side: Option<u32>) -> u32 {
    let Some(max_side) = max_side else { return 0 };
    let size = |level: u32| [header.width, header.height].map(|side| (side >> level).max(1));
    let mut whole =
        (0..header.mip_levels).filter(|&level| size(level).into_iter().all(|side| side.is_multiple_of(BLOCK_SIDE)));
    let smallest = whole.clone().next_back().unwrap_or(0);
    whole.find(|&level| size(level).into_iter().all(|side| side <= max_side)).unwrap_or(smallest)
}

/// Returns the shape of the texture a file makes in `format`, having checked that it can.
///
/// # Errors
///
/// Returns [`TextureLoadError::Unsupported`] if the file doesn't fit the target or the limits, or isn't a whole number
/// of blocks. That holds for `Rgb9e5Ufloat` too, which has no blocks, so that a file loads on every device or none.
pub(crate) fn resolve_shape(
    limits: &Limits,
    target: CompressedTarget,
    format: wgpu::TextureFormat,
    header: &ImageHeaderInfo,
    source: ImageSource<'_>,
) -> Result<TextureShape, TextureLoadError> {
    shape_of(limits, target, format, header).map_err(|reason| ImageError::Unsupported(reason).at(source.id(0)))
}

/// Returns the shape of the texture a file makes, or why it can't.
fn shape_of(
    limits: &Limits,
    target: CompressedTarget,
    format: wgpu::TextureFormat,
    header: &ImageHeaderInfo,
) -> Result<TextureShape, UnsupportedReason> {
    let size = [header.width, header.height, header.depth];
    let wrong = |problem| Err(UnsupportedReason::WrongShape { size, problem });

    // For pixels, a cubemap can also be cut from one image.
    let is_six_faces = header.depth == 6 && header.width == header.height;
    if target == CompressedTarget::Cubemap && !is_six_faces {
        return wrong(ShapeProblem::NotSixFaces);
    }
    if !header.width.is_multiple_of(BLOCK_SIDE) || !header.height.is_multiple_of(BLOCK_SIDE) {
        return wrong(ShapeProblem::PartialBlocks);
    }

    let shape = Target::from(target).texture_shape(limits, header)?;
    let bytes = texture_bytes(shape, format);
    if bytes > limits.max_texture_bytes {
        return Err(UnsupportedReason::TooManyBytes { bytes, limit: limits.max_texture_bytes });
    }
    if header.transient_bytes > limits.max_transient_bytes {
        return Err(UnsupportedReason::TooManyTransientBytes {
            bytes: header.transient_bytes,
            limit: limits.max_transient_bytes,
        });
    }
    Ok(shape)
}

/// Returns how many bytes every level takes together in `format`, or the most a `u64` holds if it's more.
pub(crate) fn texture_bytes(shape: TextureShape, format: wgpu::TextureFormat) -> u64 {
    (0..shape.mip_levels).map(|level| level_bytes(shape, level, format)).fold(0, u64::saturating_add)
}

/// Returns how many bytes a mip level takes in `format`, all its faces included, or the most a `u64` holds if it's
/// more. A level that isn't a whole number of blocks is rounded up to one.
pub(crate) fn level_bytes(shape: TextureShape, level: u32, format: wgpu::TextureFormat) -> u64 {
    let [width, height, layers] = shape.level_size(level);
    let (block_width, block_height) = format.block_dimensions();
    let block_bytes = format.block_copy_size(None).expect("a colour format's blocks have a size");
    [width.div_ceil(block_width), height.div_ceil(block_height), layers, block_bytes]
        .into_iter()
        .map(u64::from)
        .fold(1, u64::saturating_mul)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{limits::CompressionSupport, probe::testing::IMAGE};

    const LIMITS: Limits = Limits {
        max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
        max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
        max_texture_array_layers: Some(256),
        max_texture_dimension_1d: Some(8192),
        max_texture_dimension_2d: Some(8192),
        max_texture_dimension_3d: Some(2048),
        compressed_formats: CompressionSupport::all(),
    };

    const BC1: wgpu::TextureFormat = wgpu::TextureFormat::Bc1RgbaUnorm;
    const BC7: wgpu::TextureFormat = wgpu::TextureFormat::Bc7RgbaUnorm;

    /// Returns a file of this width, height and depth.
    const fn file([width, height, depth]: [u32; 3]) -> ImageHeaderInfo {
        ImageHeaderInfo { width, height, depth, ..IMAGE }
    }

    /// Returns what's wrong with a file's shape.
    fn problem(target: CompressedTarget, header: ImageHeaderInfo) -> ShapeProblem {
        match shape_of(&LIMITS, target, BC7, &header) {
            Err(UnsupportedReason::WrongShape { problem, .. }) => problem,
            result => panic!("{result:?}"),
        }
    }

    #[test]
    fn a_textures_first_level_is_the_largest_that_fits_and_can_be_one() {
        for (size, mip_levels, max_side, expected) in [
            ([2048, 2048], 12, None, 0),
            ([2048, 2048], 12, Some(4096), 0),
            ([2048, 2048], 12, Some(2048), 0),
            ([2048, 2048], 12, Some(2047), 1),
            ([2048, 2048], 12, Some(512), 2),
            // The longer side counts.
            ([512, 2048], 12, Some(1024), 1),
            // 4 is as small as a texture gets, and 256×4 where that's the shorter side.
            ([2048, 2048], 12, Some(1), 9),
            ([1024, 16], 11, Some(8), 2),
            // 1000 halves to 500 and then 250.
            ([1000, 1000], 10, Some(600), 1),
            ([1000, 1000], 10, Some(300), 1),
            // No mip levels, or nothing that could be a texture.
            ([2048, 2048], 1, Some(512), 0),
            ([1022, 1022], 1, Some(512), 0),
        ] {
            let header = ImageHeaderInfo { mip_levels, ..file([size[0], size[1], 1]) };
            assert_eq!(first_level(&header, max_side), expected, "{size:?} within {max_side:?}");
        }
    }

    #[test]
    fn textures_are_the_size_basis_makes_them() {
        macro_rules! check {
            ($file:literal, $target:expr, $size:expr, $levels:expr, $($format:expr => $expected:literal),+) => {
                let file = include_bytes!(concat!("../../../test_data/basis/", $file, ".ktx2"));
                let header = ImageHeaderInfo::probe(file).expect("the file is valid");
                $(
                    let shape = shape_of(&LIMITS, $target, $format, &header).expect("the file fits");
                    assert_eq!((shape.size, shape.mip_levels), ($size, $levels), $file);
                    let expected = include_bytes!(concat!("../../../test_data/basis/expected/", $file, ".", $expected));
                    assert_eq!(texture_bytes(shape, $format), expected.len() as u64, "{} as {:?}", $file, $format);
                )+
            };
        }
        let (d2, cubemap) = (CompressedTarget::D2, CompressedTarget::Cubemap);
        let array = CompressedTarget::D2Array;
        check!("etc1s-opaque", d2, [32, 32, 1], 6, BC1 => "bc1", BC7 => "bc7");
        check!("uastc-tall", d2, [16, 160, 1], 1, BC7 => "bc7");
        check!("uastc-hdr", d2, [16, 16, 1], 5, wgpu::TextureFormat::Bc6hRgbUfloat => "bc6h");
        check!("etc1s-array", array, [16, 16, 3], 5, BC1 => "bc1", BC7 => "bc7");
        check!("uastc-array", array, [16, 16, 3], 5, BC7 => "bc7");
        check!("etc1s-cube-array", array, [16, 16, 12], 5, BC1 => "bc1", BC7 => "bc7");
        check!("uastc-cube-array", array, [16, 16, 12], 5, BC7 => "bc7");
        check!("etc1s-cube", cubemap, [16, 16, 6], 5, BC1 => "bc1", BC7 => "bc7");
        check!("uastc-cube", cubemap, [16, 16, 6], 5, BC7 => "bc7");
    }

    #[test]
    fn a_format_without_blocks_takes_its_pixels() {
        let mipped = ImageHeaderInfo { mip_levels: 4, ..file([8, 8, 1]) };
        let format = wgpu::TextureFormat::Rgb9e5Ufloat;
        let shape = shape_of(&LIMITS, CompressedTarget::D2, format, &mipped).expect("the file fits");
        assert_eq!(texture_bytes(shape, format), (64 + 16 + 4 + 1) * 4);
    }

    #[test]
    fn the_largest_level_is_whole_blocks_in_every_format() {
        for size in [[30, 16, 1], [16, 18, 1], [2, 2, 1]] {
            for format in [BC7, wgpu::TextureFormat::Rgb9e5Ufloat] {
                let problem = ShapeProblem::PartialBlocks;
                let expected = Err(UnsupportedReason::WrongShape { size, problem });
                assert_eq!(shape_of(&LIMITS, CompressedTarget::D2, format, &file(size)), expected, "{format:?}");
            }
        }
    }

    #[test]
    fn a_2d_texture_is_one_image() {
        assert_eq!(problem(CompressedTarget::D2, file([16, 16, 3])), ShapeProblem::SeveralImages);
    }

    #[test]
    fn a_cubemap_is_six_square_images() {
        let cubemap = CompressedTarget::Cubemap;
        assert!(shape_of(&LIMITS, cubemap, BC7, &file([16, 16, 6])).is_ok());
        // One face, a strip of six, faces that aren't square, and two cubemaps.
        for size in [[16, 16, 1], [96, 16, 1], [16, 32, 6], [16, 16, 12]] {
            assert_eq!(problem(cubemap, file(size)), ShapeProblem::NotSixFaces, "{size:?}");
        }
    }

    #[test]
    fn a_2d_array_is_any_number_of_images_within_the_limit() {
        let array = |size| shape_of(&LIMITS, CompressedTarget::D2Array, BC7, &file(size));
        for size in [[16, 32, 1], [16, 32, 3], [16, 16, 6], [16, 16, 256]] {
            let shape = array(size).expect("the file fits");
            assert_eq!((shape.size, shape.grid), (size, [1, 1]));
        }
        let error = array([16, 16, 257]);
        assert!(matches!(error, Err(UnsupportedReason::TooLarge { size: [16, 16, 257], .. })), "{error:?}");
        assert_eq!(problem(CompressedTarget::D2Array, file([30, 16, 3])), ShapeProblem::PartialBlocks);
    }

    #[test]
    fn the_limits_hold() {
        let check = |limits, header| shape_of(&limits, CompressedTarget::D2, BC7, &header);

        let error = check(LIMITS, file([8196, 16, 1]));
        assert!(matches!(error, Err(UnsupportedReason::TooLarge { target: Target::D2, .. })), "{error:?}");

        // 8×8, 4×4, 2×2 and 1×1, where the last two still take a block.
        let mipped = ImageHeaderInfo { mip_levels: 4, ..file([8, 8, 1]) };
        let bytes = (4 + 1 + 1 + 1) * 16;
        assert!(check(LIMITS.with_max_texture_bytes(bytes), mipped).is_ok());
        let error = check(LIMITS.with_max_texture_bytes(bytes - 1), mipped);
        assert_eq!(error, Err(UnsupportedReason::TooManyBytes { bytes, limit: bytes - 1 }));

        let transient = ImageHeaderInfo { transient_bytes: 10, ..mipped };
        assert!(check(LIMITS.with_max_transient_bytes(10), transient).is_ok());
        let error = check(LIMITS.with_max_transient_bytes(9), transient);
        assert_eq!(error, Err(UnsupportedReason::TooManyTransientBytes { bytes: 10, limit: 9 }));
    }

    #[test]
    fn a_size_that_overflows_is_too_many_bytes() {
        let side = u32::MAX - 3;
        let limits = LIMITS.with_unlimited_dimensions().with_max_texture_bytes(u64::MAX - 1);
        let error = shape_of(&limits, CompressedTarget::Cubemap, BC7, &file([side, side, 6]));
        assert_eq!(error, Err(UnsupportedReason::TooManyBytes { bytes: u64::MAX, limit: u64::MAX - 1 }));
    }
}
