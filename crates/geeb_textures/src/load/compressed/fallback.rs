//! Loading a compressed file, or another texture where there isn't one, whole or streamed.

use geeb_core_files::{Files, FilesError, WeakFiles};

use crate::{
    error::{InvalidRequestReason, TextureLoadError},
    load::{ImageSource, ImageSources, OwnedImageSource, Target, TextureLoad, TextureLoadDescriptor, load},
};

use super::{
    CompressedLoadDescriptor, CompressedTarget, OpenTexture, StreamedTexture, TextureStream, streamed::texture_stream,
};

/// Loads a compressed file as [`load_compressed`](crate::load_compressed) does, or if it doesn't exist, loads
/// `fallback` as [`load`](crate::load) does.
///
/// It's for textures that ship compressed, and are worked on as separate images: the same call loads whichever files are
/// there. [`TextureLoad::format`] says which it was. The two should make a texture that the same shader reads, such as
/// [`CompressedFormat::RgbaSrgb`](crate::CompressedFormat::RgbaSrgb) and
/// [`Format::Rgba8UnormSrgb`](crate::Format::Rgba8UnormSrgb). Few image formats hold mip levels, so the fallback usually
/// has one level where the compressed file has them all.
///
/// Only a missing file is passed over. One that's damaged, or that the load can't take, is an error, since loading
/// something else would hide that it's broken. So is a path that's only wrong in its case, which is found natively. The
/// compressed file is always tried first, so one that's out of date hides newer images.
///
/// `files` is let go before each wait, so a load never holds up the cart's exit. Everything [`load`](crate::load) says
/// about awaiting it goes for this as well.
///
/// # Errors
///
/// Returns the first problem found with whichever was loaded. Before that, a `fallback` that could never load is
/// [`TextureLoadError::InvalidRequest`] whether or not it's needed, and so is one that makes another kind of texture, as
/// [`InvalidRequestReason::FallbackTarget`].
pub async fn load_compressed_or(
    files: Option<Files>,
    compressed: CompressedLoadDescriptor<'_>,
    fallback: TextureLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    let fallback = check(files.is_some(), &compressed, fallback)?;
    // Opening it lets the files go, and the fallback needs them again.
    let weak = files.as_ref().map(Files::downgrade);
    match OpenTexture::open_whole(files, compressed).await {
        Err(error) if is_missing(&error) => load_instead(weak, fallback, error).await,
        opened => opened?.load_whole().await,
    }
}

/// Loads a compressed file as [`load_streamed`](crate::load_streamed) does, or if it doesn't exist, loads `fallback` as
/// [`load`](crate::load) does, and hands all of it over at once.
///
/// It's to [`load_streamed`](crate::load_streamed) what [`load_compressed_or`] is to
/// [`load_compressed`](crate::load_compressed), and what that says of the two textures and of what counts as missing
/// goes for this too. Only a file that's missing from the start is passed over. One that goes away once its base has
/// arrived leaves the texture with that, and is an error.
///
/// # Errors
///
/// The stream gives [`load_compressed_or`]'s. If the texture had arrived, it's usable.
#[allow(clippy::missing_panics_doc, reason = "the fallback has as many images as it was given")]
pub fn load_streamed_or(
    files: Option<Files>,
    compressed: CompressedLoadDescriptor<'_>,
    fallback: TextureLoadDescriptor<'_>,
) -> (TextureStream, impl Future<Output = ()> + Send + use<>) {
    let files = files.map(|files| files.downgrade());
    let source = OwnedImageSource::from(compressed.source);
    let sources: Vec<_> = fallback.sources.iter().map(|&source| OwnedImageSource::from(source)).collect();
    let compressed = compressed.with_source(ImageSource::Bytes(&[]));
    let fallback = fallback.with_sources(ImageSources::new([ImageSource::Bytes(&[])]));
    let (sender, stream) = texture_stream();
    let load = async move {
        let sources: Vec<_> = sources.iter().map(OwnedImageSource::borrow).collect();
        let sources = ImageSources::try_new(&sources).expect("it's as many as there were");
        let (compressed, fallback) = (compressed.with_source(source.borrow()), fallback.with_sources(sources));
        let is_wanted = || sender.is_wanted();
        sender.finish(load_parts_or(files, compressed, fallback, is_wanted, |base| sender.send(base)).await);
    };
    (stream, load)
}

/// Loads a file or its fallback, and gives its base to `on_base` and any larger levels to the texture's channel. It
/// stops early once `is_wanted` returns `false`, or the channel is closed.
pub(crate) async fn load_parts_or(
    files: Option<WeakFiles>,
    compressed: CompressedLoadDescriptor<'_>,
    fallback: TextureLoadDescriptor<'_>,
    is_wanted: impl Fn() -> bool,
    on_base: impl FnOnce(StreamedTexture),
) -> Result<(), TextureLoadError> {
    let fallback = check(files.is_some(), &compressed, fallback)?;
    if !is_wanted() {
        return Ok(());
    }
    match OpenTexture::open(files.clone(), compressed).await {
        Err(error) if is_missing(&error) => {
            if is_wanted() {
                on_base(load_instead(files, fallback, error).await?.into());
            }
            Ok(())
        }
        opened => match opened? {
            Some(opened) => opened.load_parts(is_wanted, on_base).await,
            // The cart is exiting.
            None => Ok(()),
        },
    }
}

/// Checks a fallback before anything is loaded, or what's wrong with it would only be found where the compressed file is
/// missing.
fn check<'a>(
    has_files: bool,
    compressed: &CompressedLoadDescriptor<'_>,
    fallback: TextureLoadDescriptor<'a>,
) -> Result<TextureLoadDescriptor<'a>, TextureLoadError> {
    let fallback = fallback.validate(has_files)?;
    if !is_same_kind(compressed.target, fallback.target) {
        return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::FallbackTarget {
            compressed: compressed.target.into(),
            fallback: fallback.target,
        }));
    }
    Ok(fallback)
}

/// Returns whether there's no such file, in any case.
const fn is_missing(error: &TextureLoadError) -> bool {
    matches!(error, TextureLoadError::File(FilesError::NotFound { hint: None, .. }))
}

/// Loads the fallback, where opening the compressed file gave `missing`.
async fn load_instead(
    files: Option<WeakFiles>,
    fallback: TextureLoadDescriptor<'_>,
    missing: TextureLoadError,
) -> Result<TextureLoad, TextureLoadError> {
    let lent = files.as_ref().and_then(WeakFiles::upgrade);
    if files.is_some() && lent.is_none() {
        // The cart is exiting.
        return Err(missing);
    }
    log::info!("Loading {} instead: {missing}", fallback.sources.id(0));
    load(lent, fallback).await
}

/// Returns whether both targets make the same kind of texture, so that one binding takes either.
const fn is_same_kind(compressed: CompressedTarget, fallback: Target) -> bool {
    matches!(
        (compressed, fallback),
        (CompressedTarget::D2, Target::D2 | Target::D2Sheet(_))
            | (CompressedTarget::D2Array, Target::D2Array(_))
            | (CompressedTarget::Cubemap, Target::Cubemap)
    )
}

#[cfg(test)]
#[cfg(feature = "png")]
mod tests {
    use geeb_core_files::path::Path;

    use super::*;
    use crate::{
        load::{CompressedFormat, Format, TexMapRgba, Tiling},
        testing::{self, Data, UNLIMITED_BC as LIMITS, basis_file, finish},
    };

    /// Returns a 1×1 white PNG.
    fn png() -> Vec<u8> {
        testing::png([1, 1], png::ColorType::Grayscale, png::BitDepth::Eight, &[255])
    }

    const KTX2: &[u8] = basis_file!("uastc-opaque.ktx2");

    /// Asks for `/data/door.ktx2`.
    fn compressed() -> CompressedLoadDescriptor<'static> {
        let source = ImageSource::Path(Path::new("/data/door.ktx2"));
        CompressedLoadDescriptor::new(LIMITS, CompressedTarget::D2, CompressedFormat::Rgba, source)
    }

    /// Asks for `/data/door.png` as this target.
    fn fallback(target: Target) -> TextureLoadDescriptor<'static> {
        let source = ImageSource::Path(Path::new("/data/door.png"));
        TextureLoadDescriptor::new(LIMITS, target, Format::Rgba8Unorm(TexMapRgba::RGBA), [source])
    }

    /// Loads the door from `data`, whose files have to outlive the load.
    fn load_door(data: &Data) -> Result<TextureLoad, TextureLoadError> {
        let owner = data.files();
        finish(load_compressed_or(owner.downgrade().upgrade(), compressed(), fallback(Target::D2)))
    }

    #[test]
    fn the_compressed_file_is_used_where_there_is_one() {
        let data = Data::new(&[("door.ktx2", KTX2), ("door.png", &png())]);
        let texture = load_door(&data).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(texture.format, wgpu::TextureFormat::Bc7RgbaUnorm);
    }

    #[test]
    fn a_missing_file_gives_the_fallback() {
        let data = Data::new(&[("door.png", &png())]);
        let texture = load_door(&data).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(texture.format, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(texture.data[..], [255; 4]);
    }

    #[test]
    fn with_neither_the_fallbacks_error_is_given() {
        let data = Data::new(&[]);
        let error = load_door(&data).err().expect("there's nothing to load");
        assert!(error.to_string().contains("door.png"), "{error}");
    }

    #[test]
    fn a_broken_file_is_an_error_rather_than_the_fallback() {
        // Cut short, and not a KTX2 at all.
        for file in [&KTX2[..KTX2.len() / 2], b"<html>"] {
            let data = Data::new(&[("door.ktx2", file), ("door.png", &png())]);
            let error = load_door(&data).err().expect("the compressed file is broken");
            assert!(error.to_string().contains("door.ktx2"), "{error}");
        }
    }

    #[test]
    fn a_path_in_the_wrong_case_is_an_error_rather_than_the_fallback() {
        let data = Data::new(&[("Door.ktx2", KTX2), ("door.png", &png())]);
        let error = load_door(&data).err().expect("the path is wrong");
        assert!(matches!(error, TextureLoadError::File(FilesError::NotFound { hint: Some(_), .. })), "{error}");
    }

    #[test]
    fn a_fallback_that_could_never_load_is_found_even_if_it_isnt_needed() {
        let data = Data::new(&[("door.ktx2", KTX2), ("door.png", &png())]);
        let owner = data.files();
        let reason = |fallback| match finish(load_compressed_or(owner.downgrade().upgrade(), compressed(), fallback)) {
            Err(TextureLoadError::InvalidRequest(reason)) => reason,
            Err(error) => panic!("{error}"),
            Ok(_) => panic!("the texture loaded"),
        };

        let expected = InvalidRequestReason::FallbackTarget { compressed: Target::D2, fallback: Target::Cubemap };
        assert_eq!(reason(fallback(Target::Cubemap)), expected);
        let format = Format::Rgba8Unorm(TexMapRgba { r: crate::TexMap::R(1), ..TexMapRgba::RGBA });
        let source = ImageSource::Path(Path::new("/data/door.png"));
        let missing = TextureLoadDescriptor::new(LIMITS, Target::D2, format, [source]);
        assert!(matches!(reason(missing), InvalidRequestReason::MissingImage { index: 1, count: 1 }));

        // Only the fallback needs files.
        let in_memory = CompressedLoadDescriptor { source: ImageSource::Bytes(KTX2), ..compressed() };
        let result = finish(load_compressed_or(None, in_memory, fallback(Target::D2)));
        assert!(matches!(result, Err(TextureLoadError::InvalidRequest(InvalidRequestReason::NoFiles(_)))));
    }

    /// Streams the door from `data`, and returns its base with the load's result.
    fn stream_door(data: &Data) -> (Option<StreamedTexture>, Result<(), TextureLoadError>) {
        let owner = data.files();
        let (mut stream, load) = load_streamed_or(owner.downgrade().upgrade(), compressed(), fallback(Target::D2));
        finish(load);
        match stream.try_next().expect("it gives something") {
            Ok(base) => (Some(base), stream.try_next().map_or(Ok(()), |after| after.map(|_| panic!("a second base")))),
            Err(error) => (None, Err(error)),
        }
    }

    #[test]
    fn a_streamed_load_falls_back_to_a_whole_texture() {
        let data = Data::new(&[("door.ktx2", KTX2), ("door.png", &png())]);
        let (base, result) = stream_door(&data);
        result.expect("the compressed file is valid");
        assert_eq!(base.expect("it has a base").format, wgpu::TextureFormat::Bc7RgbaUnorm);

        let data = Data::new(&[("door.png", &png())]);
        let (base, result) = stream_door(&data);
        result.expect("the fallback is valid");
        let base = base.expect("the fallback is all base");
        assert_eq!((base.format, base.data[..].to_vec()), (wgpu::TextureFormat::Rgba8Unorm, vec![255; 4]));
        assert_eq!((base.first_level, base.mip_levels, base.later.into_levels().len()), (0, 1, 0));

        for (files, named) in [
            (vec![], "door.png"),
            (vec![("door.ktx2", &KTX2[..100]), ("door.png", b"unused")], "door.ktx2"),
            (vec![("door.ktx2", b"<html>"), ("door.png", b"unused")], "door.ktx2"),
            (vec![("door.ktx2", &png()), ("door.png", b"unused")], "plain pixels"),
        ] {
            let (base, result) = stream_door(&Data::new(&files));
            let error = result.expect_err("there's nothing to load");
            assert!(base.is_none() && error.to_string().contains(named), "{error}");
        }
    }

    #[test]
    fn the_files_going_away_in_between_gives_the_first_error() {
        let data = Data::new(&[("door.png", &png())]);
        // It's given the only handle, which it lets go as it starts to wait.
        let error = finish(load_compressed_or(Some(data.files()), compressed(), fallback(Target::D2)))
            .err()
            .expect("the files are gone");
        assert!(error.to_string().contains("door.ktx2"), "{error}");
    }

    #[test]
    fn only_targets_that_bind_alike_are_the_same_kind() {
        let sheet = Target::D2Sheet(Tiling::NONE);
        let array = Target::D2Array(Tiling::tiles_of_size(4, 4));
        let all = [Target::D1, Target::D2, sheet, array, Target::Cubemap, Target::D3(Tiling::NONE)];
        for (compressed, expected) in [
            (CompressedTarget::D2, vec![Target::D2, sheet]),
            (CompressedTarget::D2Array, vec![array]),
            (CompressedTarget::Cubemap, vec![Target::Cubemap]),
        ] {
            let same: Vec<_> = all.into_iter().filter(|&target| is_same_kind(compressed, target)).collect();
            assert_eq!(same, expected, "{compressed:?}");
        }
    }
}
