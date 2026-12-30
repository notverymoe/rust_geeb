//! Whether a texture's colour is multiplied by its alpha, worked out from its images' headers and the channel
//! mapping before anything is decoded.
//!
//! A load never converts between the two, since dividing by a low alpha loses colour, and at an alpha of 0 there's
//! nothing left to recover.

use crate::{
    error::{ImageError, InvalidRequestReason, TextureLoadError, UnsupportedReason},
    probe::ImageHeaderInfo,
};

use super::{ImageSources, TexMap, TexMapRgba};

/// Whether a texture's colour is already multiplied by its alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlphaMode {
    /// Colour is independent of alpha, as in PNG and WebP.
    Straight,

    /// Colour is multiplied by alpha, as in `OpenEXR`, and some JPEG XL and KTX2 files.
    Premultiplied,
}

impl AlphaMode {
    /// Returns the alpha mode of the texture `mapping` makes from images with these headers.
    ///
    /// Only images whose colour is read count, so a mask read through its alpha can be either kind. Where the images
    /// are opaque the two modes are the same, and it's reported as whichever was `required`. Colour that was multiplied
    /// by an alpha stays premultiplied, even if the mapping drops the alpha.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRequestReason::MixedAlpha`] if premultiplied colour is combined with an alpha it wasn't
    /// multiplied by, or with straight colour from an image with alpha, and otherwise
    /// [`UnsupportedReason::AlphaMode`] if the texture isn't as `required`.
    pub(crate) fn resolve(
        required: Option<AlphaMode>,
        mapping: TexMapRgba,
        headers: &[ImageHeaderInfo],
        sources: &ImageSources<'_>,
    ) -> Result<AlphaMode, TextureLoadError> {
        let colour_images = || {
            [mapping.r, mapping.g, mapping.b, mapping.a].into_iter().filter_map(|channel| match channel {
                TexMap::R(image) | TexMap::G(image) | TexMap::B(image) => Some(usize::from(image)),
                TexMap::A(_) | TexMap::One | TexMap::Zero => None,
            })
        };
        let premultiplied = colour_images().find(|&image| headers[image].is_premultiplied);

        let (found, image) = if let Some(image) = premultiplied {
            let belongs = |other: usize| match mapping.a {
                // The alpha has to be the one all the colour was multiplied by.
                TexMap::A(alpha) => usize::from(alpha) == other,
                TexMap::R(_) | TexMap::G(_) | TexMap::B(_) => false,
                // The alpha is dropped, so all that's left to match is how the colour was stored.
                TexMap::One | TexMap::Zero => headers[other].is_premultiplied || !headers[other].channels.alpha(),
            };
            if !colour_images().all(belongs) {
                return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::MixedAlpha(sources.id(image))));
            }
            (AlphaMode::Premultiplied, image)
        } else {
            let is_opaque = match mapping.a {
                TexMap::One => true,
                TexMap::A(alpha) => !headers[usize::from(alpha)].channels.alpha(),
                TexMap::R(_) | TexMap::G(_) | TexMap::B(_) | TexMap::Zero => false,
            };
            // With no colour at all, there's nothing that could be multiplied.
            let Some(image) = colour_images().next().filter(|_| !is_opaque) else {
                return Ok(required.unwrap_or(AlphaMode::Straight));
            };
            (AlphaMode::Straight, image)
        };

        if required.is_some_and(|required| required != found) {
            return Err(ImageError::Unsupported(UnsupportedReason::AlphaMode(found)).at(sources.id(image)));
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use AlphaMode::{Premultiplied, Straight};

    use super::*;
    use crate::{
        load::ImageSource,
        probe::{Channels, testing::IMAGE},
    };

    /// An image with no alpha.
    const OPAQUE: ImageHeaderInfo = ImageHeaderInfo { channels: Channels::Rgb, ..IMAGE };

    /// An image with straight alpha.
    const STRAIGHT: ImageHeaderInfo = ImageHeaderInfo { channels: Channels::Rgba, ..OPAQUE };

    /// An image with premultiplied alpha.
    const PREMULTIPLIED: ImageHeaderInfo = ImageHeaderInfo { is_premultiplied: true, ..STRAIGHT };

    /// The first image's colour, with the second's alpha.
    const SECONDS_ALPHA: TexMapRgba = TexMapRgba::RGB.with_alpha(TexMap::A(1));

    /// The first image's colour, with the second's red as alpha.
    const SECONDS_RED: TexMapRgba = TexMapRgba::RGB.with_alpha(TexMap::R(1));

    /// Resolves the alpha mode of images with these headers.
    fn resolve(
        required: Option<AlphaMode>,
        mapping: TexMapRgba,
        headers: &[ImageHeaderInfo],
    ) -> Result<AlphaMode, TextureLoadError> {
        let sources = vec![ImageSource::Bytes(&[]); headers.len()];
        let sources = ImageSources::try_new(&sources).expect("a pack has 1 to 4 images");
        AlphaMode::resolve(required, mapping, headers, &sources)
    }

    /// Returns whether `result` is the error for the image at `index` having the `found` mode.
    fn is_wrong_mode(result: &Result<AlphaMode, TextureLoadError>, index: usize, found: AlphaMode) -> bool {
        matches!(
            result,
            Err(TextureLoadError::Unsupported { image, reason: UnsupportedReason::AlphaMode(mode) })
                if image.index == index && *mode == found
        )
    }

    /// Returns whether `result` is the error for mixing in the premultiplied image at `index`.
    fn is_mixed(result: &Result<AlphaMode, TextureLoadError>, index: usize) -> bool {
        matches!(
            result,
            Err(TextureLoadError::InvalidRequest(InvalidRequestReason::MixedAlpha(image))) if image.index == index
        )
    }

    #[test]
    fn one_images_mode_is_reported_and_has_to_be_the_one_required() {
        for (header, mode, other) in [(STRAIGHT, Straight, Premultiplied), (PREMULTIPLIED, Premultiplied, Straight)] {
            for required in [None, Some(mode)] {
                assert_eq!(resolve(required, TexMapRgba::RGBA, &[header]).expect("the mode is accepted"), mode);
            }
            assert!(is_wrong_mode(&resolve(Some(other), TexMapRgba::RGBA, &[header]), 0, mode));
        }
    }

    #[test]
    fn an_opaque_texture_is_whichever_mode_is_required() {
        for (mapping, header) in [(TexMapRgba::RGBA, OPAQUE), (TexMapRgba::RGB, OPAQUE), (TexMapRgba::RGB, STRAIGHT)] {
            for (required, expected) in
                [(None, Straight), (Some(Straight), Straight), (Some(Premultiplied), Premultiplied)]
            {
                assert_eq!(resolve(required, mapping, &[header]).expect("an opaque texture is both"), expected);
            }
        }
    }

    #[test]
    fn premultiplied_colour_stays_so_when_its_alpha_is_dropped() {
        assert_eq!(resolve(None, TexMapRgba::RGB, &[PREMULTIPLIED]).expect("either is accepted"), Premultiplied);
        assert!(is_wrong_mode(&resolve(Some(Straight), TexMapRgba::RGB, &[PREMULTIPLIED]), 0, Premultiplied));
    }

    #[test]
    fn straight_colour_takes_its_alpha_from_anywhere() {
        // A premultiplied image's alpha is the same as a straight one's.
        for headers in [[OPAQUE, STRAIGHT], [STRAIGHT, STRAIGHT], [OPAQUE, PREMULTIPLIED]] {
            assert_eq!(resolve(Some(Straight), SECONDS_ALPHA, &headers).expect("the colour is straight"), Straight);
        }
        assert_eq!(resolve(Some(Straight), SECONDS_RED, &[OPAQUE, OPAQUE]).expect("the colour is straight"), Straight);
        // It isn't multiplied by the mask, though both images are opaque.
        assert!(is_wrong_mode(&resolve(Some(Premultiplied), SECONDS_RED, &[OPAQUE, OPAQUE]), 0, Straight));
    }

    #[test]
    fn premultiplied_colour_needs_its_own_alpha() {
        // Even where either mode is accepted.
        assert!(is_mixed(&resolve(None, SECONDS_ALPHA, &[PREMULTIPLIED, PREMULTIPLIED]), 0));
        assert!(is_mixed(&resolve(None, SECONDS_RED, &[PREMULTIPLIED, OPAQUE]), 0));
        // A mask read through its red is multiplied too.
        assert!(is_mixed(&resolve(None, SECONDS_RED, &[OPAQUE, PREMULTIPLIED]), 1));
        // Colour from two images can't both belong to one alpha.
        let two_colours = TexMapRgba { g: TexMap::G(1), ..TexMapRgba::RGBA };
        assert!(is_mixed(&resolve(None, two_colours, &[PREMULTIPLIED, OPAQUE]), 0));
    }

    #[test]
    fn packs_without_alpha_only_mix_modes_through_images_with_alpha() {
        let pack = TexMapRgba::from([0, 1, 2]);
        let mode = resolve(None, pack, &[OPAQUE, PREMULTIPLIED, PREMULTIPLIED]).expect("an opaque image is both");
        assert_eq!(mode, Premultiplied);
        assert!(is_mixed(&resolve(None, pack, &[STRAIGHT, OPAQUE, PREMULTIPLIED]), 2));
    }
}
