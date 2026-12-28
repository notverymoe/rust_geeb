//! What a texture's colour values stand for, worked out from its images' headers and the channel mapping before
//! anything is decoded.

use crate::{
    error::{ImageError, TextureLoadError, UnsupportedReason},
    probe::{ImageHeaderInfo, TransferFunction},
};

use super::{ImageSources, TexMap, TexMapRgba};

/// Returns the transfer function of the texture `mapping` makes from images with these headers, or `None` if they
/// don't say, or don't agree.
///
/// Only colour read as colour counts, since alpha is linear whichever image it comes from. An image that doesn't
/// say fits whatever is `required`, and the texture is reported as that.
///
/// # Errors
///
/// Returns [`UnsupportedReason::TransferFunction`] for the first image that says it's something else.
pub(crate) fn resolve_transfer_function(
    required: Option<TransferFunction>,
    mapping: TexMapRgba,
    headers: &[ImageHeaderInfo],
    sources: &ImageSources<'_>,
) -> Result<Option<TransferFunction>, TextureLoadError> {
    let mut images = [mapping.r, mapping.g, mapping.b].into_iter().filter_map(|channel| match channel {
        TexMap::R(image) | TexMap::G(image) | TexMap::B(image) => Some(usize::from(image)),
        TexMap::A(_) | TexMap::One | TexMap::Zero => None,
    });

    if let Some(required) = required {
        for image in images {
            if let Some(found) = headers[image].transfer_function.filter(|found| *found != required) {
                let reason = UnsupportedReason::TransferFunction { found, required };
                return Err(ImageError::Unsupported(reason).at(sources.id(image)));
            }
        }
        return Ok(Some(required));
    }
    let first = images.next().and_then(|image| headers[image].transfer_function);
    Ok(first.filter(|first| images.all(|image| headers[image].transfer_function == Some(*first))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load::ImageSource, probe::testing::IMAGE};

    /// Resolves images with these transfer functions, or gives which one was wrong.
    fn resolve(
        required: Option<TransferFunction>,
        mapping: TexMapRgba,
        images: &[Option<TransferFunction>],
    ) -> Result<Option<TransferFunction>, usize> {
        let headers: Vec<_> =
            images.iter().map(|&transfer_function| ImageHeaderInfo { transfer_function, ..IMAGE }).collect();
        let sources = vec![ImageSource::Bytes(&[]); images.len()];
        let sources = ImageSources::try_new(&sources).expect("a pack has 1 to 4 images");
        resolve_transfer_function(required, mapping, &headers, &sources).map_err(rejected)
    }

    /// Returns which image an error is about.
    fn rejected(error: TextureLoadError) -> usize {
        match error {
            TextureLoadError::Unsupported { image, reason: UnsupportedReason::TransferFunction { .. } } => image.index,
            error => panic!("{error:?}"),
        }
    }

    #[test]
    fn it_is_reported_where_the_images_agree() {
        assert_eq!(resolve(None, TexMapRgba::RGBA, &[Some(TransferFunction::Pq)]), Ok(Some(TransferFunction::Pq)));
        assert_eq!(resolve(None, TexMapRgba::RGBA, &[None]), Ok(None));

        let pack = TexMapRgba::from([0, 1, 1]);
        assert_eq!(
            resolve(None, pack, &[Some(TransferFunction::Linear), Some(TransferFunction::Linear)]),
            Ok(Some(TransferFunction::Linear))
        );
        for images in [
            [Some(TransferFunction::Linear), Some(TransferFunction::Srgb)],
            [Some(TransferFunction::Linear), None],
            [None, Some(TransferFunction::Linear)],
        ] {
            assert_eq!(resolve(None, pack, &images), Ok(None), "{images:?}");
        }
    }

    #[test]
    fn a_requirement_only_rejects_an_image_that_says_otherwise() {
        let pack = TexMapRgba::from([0, 1, 1]);
        assert_eq!(
            resolve(Some(TransferFunction::Srgb), pack, &[Some(TransferFunction::Srgb), None]),
            Ok(Some(TransferFunction::Srgb))
        );
        assert_eq!(resolve(Some(TransferFunction::Srgb), pack, &[None, Some(TransferFunction::Linear)]), Err(1));
        assert_eq!(resolve(Some(TransferFunction::Linear), TexMapRgba::RGBA, &[Some(TransferFunction::Srgb)]), Err(0));
    }

    #[test]
    fn images_read_for_alpha_do_not_count() {
        // From a mask's alpha, and from its red.
        for alpha in [TexMap::A(1), TexMap::R(1)] {
            let mapping = TexMapRgba::RGB.with_alpha(alpha);
            assert_eq!(
                resolve(None, mapping, &[Some(TransferFunction::Srgb), Some(TransferFunction::Linear)]),
                Ok(Some(TransferFunction::Srgb))
            );
            assert_eq!(
                resolve(
                    Some(TransferFunction::Srgb),
                    mapping,
                    &[Some(TransferFunction::Srgb), Some(TransferFunction::Linear)]
                ),
                Ok(Some(TransferFunction::Srgb))
            );
        }
    }
}
