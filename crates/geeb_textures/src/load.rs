//! The load of images into a texture of pixels: what it's asked for, what it gives, and the steps between.

use std::{borrow::Cow, io::Cursor};

use geeb_core_files::Files;
use geeb_core_jobs::yield_if_due;

use super::{
    decode::placement::Placement,
    error::{ImageError, ImageId, InvalidRequestReason, ShapeProblem, TextureLoadError, UnsupportedReason},
    limits::Limits,
    probe::{Channels, Encoding, ImageHeaderInfo, ImageKind, PixelEncoding, TransferFunction},
};

mod alpha;
mod descriptor;
mod format;
mod mapping;
pub(crate) mod shape;
mod source;
mod target;
mod texture;
mod tiling;
mod transfer;
mod turn;

pub use alpha::AlphaMode;
pub use descriptor::TextureLoadDescriptor;
pub use format::Format;
pub use mapping::{TexMap, TexMapR, TexMapRg, TexMapRgba};
pub use source::ImageSource;
pub use target::Target;
pub use texture::{TextureData, TextureLoad};
pub use tiling::Tiling;

use shape::TextureShape;
use source::ImageSources;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use texture::Frame;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use super::web::{
    choice,
    image::{BrowserImage, Refusal},
};

/// Loads images into a texture, all of them read and checked before any is decoded.
///
/// `files` is only needed for images given by path. It's let go before the first wait, so a load never holds up the
/// cart's exit.
///
/// On web, the browser decodes the images it can, away from the page's thread, and keeps their pixels until
/// [`TextureData::read`]. [`TextureLoadDescriptor::with_browser_decoding`] turns that off.
///
/// Await it in a job. It yields between steps, but a few of GEEB's own decoders' can't be split: a whole WebP, a scan of
/// a progressive JPEG, a block of an `OpenEXR`, and parts of a large JPEG XL. Dropping it stops it at its next yield.
///
/// GEEB's decoders take turns: one load at a time on web, and natively one for each core but one. Memory stays near what
/// a single load takes however many there are, and they finish as soon. So don't start a load and then leave it
/// neither polled nor dropped, since the others wait behind it.
///
/// # Errors
///
/// Returns the first problem found. See [`TextureLoadError`] for the four kinds.
pub async fn load(
    files: Option<Files>,
    descriptor: TextureLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    #[cfg_attr(
        not(all(target_family = "wasm", target_os = "unknown")),
        allow(unused_variables, reason = "only web builds have a browser to decode in")
    )]
    let TextureLoadDescriptor { limits, target, format, alpha_mode, transfer_function, browser_decoding, sources } =
        descriptor.validate(files.is_some())?;

    let images = load_image_bytes_and_probe(files, &sources).await?;

    for (i, (_, header)) in images.iter().enumerate() {
        // Basis blocks can't be converted or packed, so they need the compressed load.
        if let Encoding::Basis(kind) = header.encoding {
            return Err(ImageError::Unsupported(UnsupportedReason::Basis(kind)).at(sources.id(i)));
        }
        if header.is_animated {
            return Err(ImageError::Unsupported(UnsupportedReason::Animated).at(sources.id(i)));
        }
    }

    let headers: Vec<_> = images.iter().map(|(_, header)| *header).collect();
    let shape = TextureShape::resolve(&limits, target, format, &headers, &sources)?;
    let alpha_mode = AlphaMode::resolve(alpha_mode, format.mapping(), &headers, &sources)?;
    let transfer_function = TransferFunction::resolve(transfer_function, format.mapping(), &headers, &sources)?;

    let dst_len = shape.bytes(format);
    // The limits can be raised past what an allocation can be, which is half of the address space.
    let largest = headers.iter().map(|header| header.transient_bytes).fold(dst_len, u64::max);
    if isize::try_from(largest).is_err() {
        return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::TooLarge(largest)));
    }
    let mut data = TextureData::new(dst_len as usize);
    // Held from GEEB's first decode to its last, so it covers the texture as well as what decoding takes.
    let mut turn = None;

    for (i, (src, header)) in images.iter().enumerate() {
        let placement = Placement::new(
            header.orientation,
            [header.width, header.height],
            shape.tile,
            shape.size[2],
            format.pixel_bytes(),
        );

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if browser_decoding && let Some(mime) = choice::browser_type(header, src) {
            match BrowserImage::decode(mime, src, header).await {
                Ok(image) => {
                    data.add_frame(Frame { image, id: sources.id(i), format, placement });
                    continue;
                }
                // Another browser may well take it, so it's nothing to warn about.
                Err(Refusal::Type) => log::debug!("The browser doesn't decode {}, so GEEB does", header.kind),
                Err(Refusal::Failed(reason)) => {
                    log::warn!("The browser couldn't decode {}, so GEEB will: {reason}", sources.id(i));
                }
            }
        }

        if turn.is_none() {
            turn = Some(turn::take_decode_turn().await);
        }
        let index = i as u8;
        let dst = data.bytes_mut().await;
        let decoded: Result<(), ImageError> = match header.kind {
            #[cfg(feature = "png")]
            ImageKind::Png => super::decode::png::decode(dst, Cursor::new(src), format, placement, index).await,
            #[cfg(feature = "jpeg")]
            ImageKind::Jpeg => super::decode::jpeg::decode(dst, src, format, header.channels, placement, index).await,
            #[cfg(feature = "webp")]
            ImageKind::WebP => super::decode::webp::decode(dst, src, format, placement, index).await,
            #[cfg(feature = "radiance")]
            ImageKind::Radiance => super::decode::radiance::decode(dst, src, format, placement, index).await,

            #[cfg(feature = "jxl")]
            ImageKind::JpegXl => super::decode::jxl::decode(dst, src, format, header, placement, index).await,
            #[cfg(feature = "exr")]
            ImageKind::OpenExr => super::decode::exr::decode(dst, src, format, header, shape, index).await,
            #[cfg(feature = "ktx2")]
            ImageKind::Ktx2 => super::decode::ktx2::decode(dst, src, format, header, shape, index).await,

            #[cfg(not(all(
                feature = "png",
                feature = "webp",
                feature = "ktx2",
                feature = "jxl",
                feature = "exr",
                feature = "jpeg",
                feature = "radiance"
            )))]
            _ => unreachable!("the probe rejects formats that are turned off"),
        };
        decoded.map_err(|error| error.at(sources.id(i)))?;
    }

    Ok(TextureLoad {
        format: format.wgpu_format(),
        target,
        size: shape.size,
        mip_levels: shape.mip_levels,
        alpha_mode,
        transfer_function,
        grid: shape.grid,
        data,
    })
}

async fn load_image_bytes_and_probe<'a>(
    files: Option<Files>,
    sources: &ImageSources<'a>,
) -> Result<Vec<(Cow<'a, [u8]>, ImageHeaderInfo)>, TextureLoadError> {
    let mut entries = Vec::<(Cow<'_, [u8]>, Option<ImageHeaderInfo>)>::new();

    // Queue all reads, less latency than sequential awaits
    let mut read = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        match source {
            ImageSource::Bytes(bytes) => entries.push((Cow::Borrowed(bytes), None)),
            ImageSource::Path(path) => {
                let Some(files) = &files else {
                    let reason = InvalidRequestReason::NoFiles(path.to_relative_path_buf());
                    return Err(TextureLoadError::InvalidRequest(reason));
                };
                entries.push((Cow::Borrowed(&[]), None)); // Placeholder for fulfillment
                read.push((i, files.read_bytes(path)));
            }
        }
    }

    // Drop files now so we don't hold things up
    drop(files);

    // Probe for the image kind while we wait for reads
    for (i, (data, header)) in &mut entries.iter_mut().enumerate() {
        if header.is_none() && !read.iter().any(|(j, _)| i == *j) {
            *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources.id(i)))?);
            yield_if_due().await;
        }
    }

    // Await on all pending reads
    for (i, read) in read {
        let (data, header) = &mut entries[i];
        *data = Cow::Owned(read.await?);
        *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources.id(i)))?);
        yield_if_due().await;
    }

    Ok(entries.into_iter().map(|(data, header)| (data, header.unwrap())).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, pin::pin, time::Duration};

    use geeb_core_files::{DirBaseNative, FilesIdentity, FilesSettings, path::Path, poll_once};

    use super::*;
    use crate::limits::CompressionSupport;

    /// Runs a load to its end.
    fn run(
        files: Option<Files>,
        target: Target,
        mapping: TexMapRgba,
        sources: &[ImageSource<'_>],
    ) -> Result<TextureLoad, TextureLoadError> {
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let descriptor = TextureLoadDescriptor::try_new(limits, target, Format::Rgba8Unorm(mapping), sources)?;
        finish(load(files, descriptor))
    }

    /// Polls a load until it's done, which takes a while where it reads files.
    fn finish<T>(load: impl Future<Output = T>) -> T {
        let mut load = pin!(load);
        for _ in 0..5000 {
            if let Some(result) = poll_once(load.as_mut()) {
                return result;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the load never finished");
    }

    /// Returns the error of a load that fails before it decodes anything.
    fn error(files: Option<Files>, mapping: TexMapRgba, sources: &[ImageSource<'_>]) -> TextureLoadError {
        run(files, Target::D2, mapping, sources).err().expect("the load fails")
    }

    /// Returns an 8-bit PNG whose pixels `pixel` gives by column and row, with `exif` as its metadata if it has any.
    #[cfg(feature = "png")]
    fn png<const N: usize>(
        [width, height]: [u32; 2],
        color: png::ColorType,
        exif: Option<&[u8]>,
        pixel: impl Fn(u32, u32) -> [u8; N],
    ) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("the settings are valid");
        if let Some(exif) = exif {
            writer.write_chunk(png::chunk::eXIf, exif).expect("the chunk is written");
        }
        let pixels: Vec<u8> = (0..width * height).flat_map(|index| pixel(index % width, index / width)).collect();
        writer.write_image_data(&pixels).expect("the pixels fit");
        writer.finish().expect("the file is written");
        file
    }

    #[cfg(feature = "png")]
    #[test]
    fn packed_pngs_load_into_every_target() {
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
                    let (x, y) = if is_cut {
                        (layer % 3 * 4 + tile_x, layer / 3 * 4 + tile_y)
                    } else {
                        (index % 12, index / 12)
                    };
                    [x as u8, y as u8, grey_at(x, y), 255]
                })
                .collect();
            let bytes = texture.data.into_bytes();
            assert_eq!(bytes[..], expected[..], "{target:?}");
        }
    }

    #[cfg(feature = "png")]
    #[test]
    fn an_animation_is_unsupported() {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 1, 1);
        encoder.set_animated(1, 0).expect("one frame is enough");
        let mut writer = encoder.write_header().expect("the settings are valid");
        writer.write_image_data(&[0]).expect("the pixels fit");
        writer.finish().expect("the file is written");

        let error = error(None, TexMapRgba::RGBA, &[ImageSource::Bytes(&file)]);
        let TextureLoadError::Unsupported { reason, .. } = error else { panic!("{error:?}") };
        assert_eq!(reason, UnsupportedReason::Animated);
    }

    #[cfg(feature = "png")]
    #[test]
    fn a_turned_png_loads_upright() {
        // Big-endian Exif with one entry: the orientation, a quarter turn clockwise.
        let exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let file = png([3, 2], png::ColorType::Grayscale, Some(exif), |x, y| [(y * 3 + x) as u8]);
        let texture = run(None, Target::D2, TexMapRgba::RGBA, &[ImageSource::Bytes(&file)]);
        let texture = texture.unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(texture.size, [2, 3, 1]);
        let bytes = texture.data.into_bytes();
        // Stored as 0 1 2 over 3 4 5, whose first row becomes the last column.
        assert_eq!(bytes.iter().copied().step_by(4).collect::<Vec<_>>(), [3, 0, 4, 1, 5, 2]);
    }

    /// Returns the cart's files, with `/data/` at `dir`.
    fn files(dir: PathBuf) -> Files {
        let identity = FilesIdentity {
            qualifier: "moe".to_owned(),
            organization: "notvery".to_owned(),
            application: "geeb-textures-test".to_owned(),
        };
        let mut settings = FilesSettings::default();
        settings.on_native.data_base = DirBaseNative::Absolute;
        settings.on_native.data_dir = dir;
        Files::new(&identity, settings).expect("the files are set up")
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
        for count in [0, 5] {
            let error = error(None, TexMapRgba::RGBA, &vec![ImageSource::Bytes(b""); count]);
            let TextureLoadError::InvalidRequest(reason) = error else { panic!("{error:?}") };
            assert_eq!(reason, InvalidRequestReason::ImageCount(count));
        }
    }

    #[cfg(feature = "radiance")]
    #[test]
    fn a_hostile_header_is_an_error_even_if_little_is_taken() {
        // Rows of 48 GB, of which one pixel is wanted.
        let file = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 4000000000\n";
        let target = Target::D2Array(Tiling::tiles_of_size(1, 1).first(1));
        let format = Format::Rgba16Float(TexMapRgba::RGBA);
        let descriptor = |limits| TextureLoadDescriptor::new(limits, target, format, [ImageSource::Bytes(file)]);
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let error = finish(load(None, descriptor(limits))).err().expect("the load fails");
        let TextureLoadError::Unsupported { reason, .. } = error else { panic!("{error:?}") };
        let limit = Limits::DEFAULT_MAX_TEXTURE_BYTES;
        assert_eq!(reason, UnsupportedReason::TooManyTransientBytes { bytes: 48_000_000_000, limit });
    }

    #[test]
    fn a_missing_file_is_a_file_error() {
        let dir = std::env::temp_dir().join(format!("geeb-textures-missing-{}", std::process::id()));
        let error = error(Some(files(dir)), TexMapRgba::RGBA, &[ImageSource::Path(Path::new("/data/door.png"))]);
        assert!(matches!(error, TextureLoadError::File(geeb_core_files::FilesError::NotFound { .. })));
    }

    #[test]
    fn a_files_probe_error_names_its_path() {
        let dir = std::env::temp_dir().join(format!("geeb-textures-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the directory is created");
        std::fs::write(dir.join("page.png"), "<html>").expect("the file is written");
        let error =
            error(Some(files(dir.clone())), TexMapRgba::RGBA, &[ImageSource::Path(Path::new("/data/page.png"))]);
        std::fs::remove_dir_all(&dir).expect("the directory is removed");

        let TextureLoadError::Unsupported { image, reason: UnsupportedReason::Unrecognized(start) } = error else {
            panic!("{error:?}");
        };
        assert_eq!(image, ImageId { index: 0, path: Some("/data/page.png".into()) });
        assert_eq!(start, b"<html>");
    }

    #[cfg(feature = "ktx2")]
    #[test]
    fn a_load_of_pixels_rejects_basis() {
        use crate::probe::{BasisKind, ktx2::testing::ETC1S};

        let error = error(None, TexMapRgba::RGBA, &[ImageSource::Bytes(&ETC1S.bytes())]);
        let TextureLoadError::Unsupported { reason, .. } = error else { panic!("{error:?}") };
        assert_eq!(reason, UnsupportedReason::Basis(BasisKind::Etc1s));
    }

    #[cfg(feature = "ktx2")]
    #[test]
    fn a_load_only_takes_straight_alpha_by_default() {
        use crate::probe::ktx2::testing::{File, RGBA8};

        let file = File { is_premultiplied: true, ..RGBA8 };
        let error = error(None, TexMapRgba::RGBA, &[ImageSource::Bytes(&file.bytes())]);
        let TextureLoadError::Unsupported { reason, .. } = error else { panic!("{error:?}") };
        assert_eq!(reason, UnsupportedReason::AlphaMode(AlphaMode::Premultiplied));
    }
}
