//! The load of images into a texture of pixels: what it's asked for, what it gives, and the steps between.

use std::borrow::Cow;

use geeb_core_files::Files;

mod alpha;
mod descriptor;
mod format;
mod mapping;
mod source;
mod texture;

pub use alpha::AlphaMode;
pub use descriptor::TextureLoadDescriptor;
pub use format::Format;
pub use mapping::{TexMap, TexMapR, TexMapRg, TexMapRgba};
pub use source::ImageSource;
pub use texture::{TextureData, TextureLoad};

use source::ImageSources;

use super::{
    error::{ImageError, InvalidRequestReason, TextureLoadError, UnsupportedReason},
    probe::{Encoding, ImageHeaderInfo},
};

pub async fn load(
    files: Option<Files>,
    descriptor: TextureLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    let TextureLoadDescriptor { limits, format, alpha_mode, sources } = descriptor.validate(files.is_some())?;

    let images = load_image_bytes_and_probe(files, &sources).await?;

    // Basis blocks can't be converted or packed, so they need the compressed load.
    for (i, (_, header)) in images.iter().enumerate() {
        if let Encoding::Basis(kind) = header.encoding {
            return Err(ImageError::Unsupported(UnsupportedReason::Basis(kind)).at(sources.id(i)));
        }
    }

    let headers: Vec<_> = images.iter().map(|(_, header)| *header).collect();
    let alpha_mode = alpha::resolve(alpha_mode, format.mapping(), &headers, &sources)?;

    todo!()
}

async fn load_image_from_bytes(data: &[u8]) -> Result<TextureData, TextureLoadError> {
    todo!()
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
            *header = Some(ImageHeaderInfo::try_from(data).map_err(|error| error.at(sources.id(i)))?);
        }
    }

    // Await on all pending reads
    for (i, read) in read {
        let (data, header) = &mut entries[i];
        *data = Cow::Owned(read.await?);
        *header = Some(ImageHeaderInfo::try_from(data).map_err(|error| error.at(sources.id(i)))?);
    }

    Ok(entries.into_iter().map(|(data, header)| (data, header.unwrap())).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, pin::pin, time::Duration};

    use geeb_core_files::{DirBaseNative, FilesIdentity, FilesSettings, path::Path, poll_once};

    use super::*;
    use crate::{
        error::ImageId,
        limits::{CompressionSupport, Limits},
    };

    /// Returns the error of a load that fails before it decodes anything.
    fn error(files: Option<Files>, mapping: TexMapRgba, sources: &[ImageSource<'_>]) -> TextureLoadError {
        let limits = Limits {
            max_image_decode_bytes: Limits::DEFAULT_MAX_IMAGE_DECODE_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let descriptor = TextureLoadDescriptor::try_new(limits, Format::Rgba8Unorm(mapping), sources);
        let mut load = pin!(load(files, descriptor));
        for _ in 0..5000 {
            if let Some(result) = poll_once(load.as_mut()) {
                return result.err().expect("the load fails");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the load never finished");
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
