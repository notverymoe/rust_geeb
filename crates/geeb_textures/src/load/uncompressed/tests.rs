use geeb_core_files::path::Path;

use super::*;
use crate::{
    error::{ImageId, TextureLoadError, UnsupportedReason},
    load::{ImageSource, TexMapRgba},
    testing::{Data, UNLIMITED, finish},
};

/// Runs a load to its end.
fn run(
    files: Option<Files>,
    target: Target,
    mapping: TexMapRgba,
    sources: &[ImageSource<'_>],
) -> Result<TextureLoad, TextureLoadError> {
    finish(load(files, TextureLoadDescriptor::try_new(UNLIMITED, target, Format::Rgba8Unorm(mapping), sources)?))
}

/// Returns the error of a 2D load that fails before it decodes anything.
fn error(files: Option<Files>, mapping: TexMapRgba, sources: &[ImageSource<'_>]) -> TextureLoadError {
    run(files, Target::D2, mapping, sources).err().expect("the load fails")
}

/// Returns why a file can't be loaded as 2D RGBA8.
#[cfg(any(feature = "png", feature = "ktx2"))]
fn reason(file: &[u8]) -> UnsupportedReason {
    crate::testing::unsupported(run(None, Target::D2, TexMapRgba::RGBA, &[ImageSource::Bytes(file)])).1
}

/// Returns an 8-bit PNG whose pixels `pixel` gives by column and row, with `exif` as its metadata if it has any.
#[cfg(feature = "png")]
fn png<const N: usize>(
    [width, height]: [u32; 2],
    color: png::ColorType,
    exif: Option<Vec<u8>>,
    pixel: impl Fn(u32, u32) -> [u8; N],
) -> Vec<u8> {
    let pixels: Vec<u8> = (0..width * height).flat_map(|index| pixel(index % width, index / width)).collect();
    let chunks = exif.map(|exif| (png::chunk::eXIf, exif));
    crate::testing::png_with([width, height], color, png::BitDepth::Eight, &pixels, |_| {}, chunks.as_slice())
}

#[cfg(feature = "png")]
#[test]
fn packed_pngs_load_into_every_target() {
    use crate::load::{TexMap, Tiling};

    // A 3 by 2 sheet of 4 by 4 tiles, as colour and as grey.
    let grey_at = |x: u32, y: u32| (x * 10 + y) as u8;
    let colour = png([12, 8], png::ColorType::Rgb, None, |x, y| [x as u8, y as u8, 99]);
    let grey = png([12, 8], png::ColorType::Grayscale, None, |x, y| [grey_at(x, y)]);
    let sources = [ImageSource::Bytes(&colour), ImageSource::Bytes(&grey)];
    let mapping = TexMapRgba { r: TexMap::R(0), g: TexMap::G(0), b: TexMap::R(1), a: TexMap::One };

    let tiles = Tiling::tiles_of_size(4, 4);
    for (target, size, grid) in [
        (Target::D1, [96, 1, 1], [1, 1]),
        (Target::D2, [12, 8, 1], [1, 1]),
        (Target::D2Sheet(tiles), [12, 8, 1], [3, 2]),
        (Target::D2Array(tiles), [4, 4, 6], [3, 2]),
        (Target::Cubemap, [4, 4, 6], [3, 2]),
        (Target::D3(tiles), [4, 4, 6], [3, 2]),
    ] {
        let texture = run(None, target, mapping, &sources).unwrap_or_else(|error| panic!("{target:?}: {error}"));
        assert_eq!((texture.size, texture.grid, texture.mip_levels), (size, grid, 1), "{target:?}");
        assert_eq!(texture.format, wgpu::TextureFormat::Rgba8Unorm);

        let is_cut = size[2] > 1;
        let expected: Vec<u8> = (0..96)
            .flat_map(|index| {
                let (layer, tile_x, tile_y) = (index / 16, index % 4, index / 4 % 4);
                let (x, y) =
                    if is_cut { (layer % 3 * 4 + tile_x, layer / 3 * 4 + tile_y) } else { (index % 12, index / 12) };
                [x as u8, y as u8, grey_at(x, y), 255]
            })
            .collect();
        let bytes = texture.data;
        assert_eq!(bytes[..], expected[..], "{target:?}");
    }
}

#[cfg(feature = "png")]
#[test]
fn an_animation_is_unsupported() {
    let set_up =
        |encoder: &mut png::Encoder<'_, &mut Vec<u8>>| encoder.set_animated(1, 0).expect("one frame is enough");
    let (grey, eight) = (png::ColorType::Grayscale, png::BitDepth::Eight);
    assert_eq!(reason(&crate::testing::png_with([1, 1], grey, eight, &[0], set_up, &[])), UnsupportedReason::Animated);
}

#[cfg(feature = "png")]
#[test]
fn a_turned_png_loads_upright() {
    // Big-endian Exif with one entry: the orientation, a quarter turn clockwise.
    let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
    let file = png([3, 2], png::ColorType::Grayscale, Some(exif), |x, y| [(y * 3 + x) as u8]);
    let texture = run(None, Target::D2, TexMapRgba::RGBA, &[ImageSource::Bytes(&file)]);
    let texture = texture.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(texture.size, [2, 3, 1]);
    let bytes = texture.data;
    // Stored as 0 1 2 over 3 4 5, whose first row becomes the last column.
    assert_eq!(bytes.iter().copied().step_by(4).collect::<Vec<_>>(), [3, 0, 4, 1, 5, 2]);
}

#[test]
fn a_mapping_that_reads_a_missing_image_is_an_invalid_request() {
    let error = error(None, [0, 1, 2].into(), &[ImageSource::Bytes(b""), ImageSource::Bytes(b"")]);
    assert!(matches!(
        error,
        TextureLoadError::InvalidRequest(InvalidRequestReason::MissingImage { index: 2, count: 2 })
    ));
}

#[test]
fn a_path_without_files_is_an_invalid_request() {
    let error = error(None, TexMapRgba::RGBA, &[ImageSource::Path(Path::new("/data/door.png"))]);
    assert!(matches!(error, TextureLoadError::InvalidRequest(InvalidRequestReason::NoFiles(_))));
}

#[test]
fn no_images_or_too_many_is_an_invalid_request() {
    for count in 0..=5 {
        // As many as there can be only fail once they're looked at.
        let error = error(None, TexMapRgba::RGBA, &vec![ImageSource::Bytes(b""); count]);
        let expected = InvalidRequestReason::ImageCount(count);
        let is_rejected = matches!(&error, TextureLoadError::InvalidRequest(reason) if *reason == expected);
        assert_eq!(is_rejected, !(1..=4).contains(&count), "{count}: {error}");
    }
}

#[cfg(feature = "radiance")]
#[test]
fn a_hostile_header_is_an_error_even_if_little_is_taken() {
    // Rows of 48 GB, of which one pixel is wanted.
    let file = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 4000000000\n";
    let target = Target::D2Array(crate::load::Tiling::tiles_of_size(1, 1).first(1));
    let format = Format::Rgba16Float(TexMapRgba::RGBA);
    let descriptor = TextureLoadDescriptor::new(UNLIMITED, target, format, [ImageSource::Bytes(file)]);
    let limit = UNLIMITED.max_transient_bytes;
    let expected = UnsupportedReason::TooManyTransientBytes { bytes: 48_000_000_000, limit };
    assert_eq!(crate::testing::unsupported(finish(load(None, descriptor))).1, expected);
}

#[test]
fn a_missing_file_is_a_file_error() {
    let files = Data::new(&[]).files();
    let error = error(Some(files), TexMapRgba::RGBA, &[ImageSource::Path(Path::new("/data/door.png"))]);
    assert!(matches!(error, TextureLoadError::File(geeb_core_files::FilesError::NotFound { .. })));
}

#[test]
fn a_files_probe_error_names_its_path() {
    let data = Data::new(&[("page.png", b"<html>")]);
    let path = [ImageSource::Path(Path::new("/data/page.png"))];
    let TextureLoadError::Unsupported { image, reason } = error(Some(data.files()), TexMapRgba::RGBA, &path) else {
        panic!("it isn't an image");
    };
    assert_eq!(image, ImageId { index: 0, path: Some("/data/page.png".into()) });
    assert_eq!(reason, UnsupportedReason::Unrecognized(b"<html>".to_vec()));
}

#[cfg(feature = "ktx2")]
#[test]
fn a_load_of_pixels_rejects_basis() {
    use crate::{ktx2::testing::ETC1S, probe::BasisKind};

    assert_eq!(reason(&ETC1S.bytes()), UnsupportedReason::BasisEncoding(BasisKind::Etc1s));
}

#[cfg(feature = "ktx2")]
#[test]
fn a_load_only_takes_straight_alpha_by_default() {
    use crate::{
        ktx2::testing::{File, RGBA8},
        load::AlphaMode,
    };

    let file = File { is_premultiplied: true, ..RGBA8 };
    assert_eq!(reason(&file.bytes()), UnsupportedReason::AlphaMode(AlphaMode::Premultiplied));
}
