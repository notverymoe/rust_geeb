//! The errors a texture load reports, by what a cart would do about them.

use std::{borrow::Cow, fmt};

use geeb_core_files::{FilesError, path::PathBuf};

use super::{
    load::AlphaMode,
    probe::{BasisKind, ImageKind},
};

/// Why a texture couldn't be loaded, by what a cart would do about it: fix its request, treat the file as
/// missing, or replace the image.
///
/// The detail sits in the inner types, which can grow without breaking a cart's `match` on these four.
#[derive(Debug, thiserror::Error)]
pub enum TextureLoadError {
    /// The request doesn't make sense, which is a bug in the cart.
    #[error("the texture can't be loaded as asked: {0}")]
    InvalidRequest(InvalidRequestReason),

    /// An image's file couldn't be read. The error names its path.
    #[error(transparent)]
    File(#[from] FilesError),

    /// An image may be fine, but this load can't take it: export it another way, or turn on its format.
    #[error("{image} isn't supported: {reason}")]
    Unsupported {
        /// Which image.
        image: ImageId,

        /// What isn't supported. It's part of the message, so it isn't also the error's source.
        reason: UnsupportedReason,
    },

    /// An image's data is damaged or cut short.
    #[error("{image} is damaged: {reason}")]
    Malformed {
        /// Which image.
        image: ImageId,

        /// What's wrong with it, often in its decoder's words.
        reason: Cow<'static, str>,
    },
}

/// What's wrong with a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidRequestReason {
    /// The channel mapping reads an image that wasn't given.
    #[error("the channel mapping reads image {index}, counting from 0, but the load has {count}")]
    MissingImage {
        /// The image the mapping reads.
        index: u8,

        /// How many images were given.
        count: usize,
    },

    /// An image was given by path, but the load wasn't given the files to read it with.
    #[error("{} is a path, but the load was given no files", .0.as_str())]
    NoFiles(PathBuf),

    /// The channel mapping combines this image's premultiplied colour with another's colour or alpha. It was only
    /// multiplied by its own alpha, so the result would be neither straight nor premultiplied.
    #[error("{0} is premultiplied by its own alpha, so its colour can't be combined with any other colour or alpha")]
    MixedAlpha(ImageId),
}

/// What about an image isn't supported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UnsupportedReason {
    /// It isn't in any format GEEB knows. Holds its first few bytes, which often show what it is, such as a
    /// web page sent in place of a missing file.
    #[error("its format isn't one GEEB reads; it starts with \"{}\"", .0.escape_ascii())]
    Unrecognized(Vec<u8>),

    /// Its format's decoder was left out of this build.
    #[error("it's {kind}, and the `{feature}` feature of `geeb-textures` is off")]
    FeatureDisabled {
        /// The image's format.
        kind: ImageKind,

        /// The Cargo feature that turns it on.
        feature: &'static str,
    },

    /// It's Basis Universal, which is transcoded for the GPU rather than decoded to pixels.
    #[error("it's Basis Universal ({0}), which can't be loaded as pixels")]
    Basis(BasisKind),

    /// Its colour has this alpha mode, and the load asked for the other.
    #[error("{}", match .0 {
        AlphaMode::Straight => "its colour is straight, and the load only takes premultiplied",
        AlphaMode::Premultiplied => {
            "its colour is premultiplied by its alpha, and the load only takes straight; \
             `with_alpha_mode(None)` takes either"
        }
    })]
    AlphaMode(AlphaMode),

    /// Its format is supported, but not something this file uses.
    #[error("{0}")]
    Contents(Cow<'static, str>),
}

/// Which of a load's images an error is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageId {
    /// Its place among the load's images, counted from 0, as the channel mapping does.
    pub index: usize,

    /// Its path, if it was given by one.
    pub path: Option<PathBuf>,
}

impl fmt::Display for ImageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "image {}", self.index)?;
        match &self.path {
            Some(path) => write!(f, " ({})", path.as_str()),
            None => Ok(()),
        }
    }
}

/// Why an image couldn't be probed or decoded, from code that only sees its bytes. [`at`](Self::at) adds which image it
/// was.
#[derive(Debug)]
#[cfg_attr(
    not(all(
        feature = "png",
        feature = "webp",
        feature = "ktx2",
        feature = "jxl",
        feature = "exr",
        feature = "jpeg",
        feature = "radiance"
    )),
    allow(dead_code, reason = "with every format off, nothing can be malformed")
)]
pub(crate) enum ImageError {
    /// Becomes [`TextureLoadError::Unsupported`].
    Unsupported(UnsupportedReason),

    /// Becomes [`TextureLoadError::Malformed`].
    Malformed(Cow<'static, str>),
}

#[cfg_attr(
    not(all(
        feature = "png",
        feature = "webp",
        feature = "ktx2",
        feature = "jxl",
        feature = "exr",
        feature = "jpeg",
        feature = "radiance"
    )),
    allow(dead_code, reason = "each is only used by some formats")
)]
impl ImageError {
    /// Returns the error for a file that uses `contents`, which its probe doesn't take.
    pub(crate) fn unsupported(contents: impl Into<Cow<'static, str>>) -> Self {
        Self::Unsupported(UnsupportedReason::Contents(contents.into()))
    }

    /// Returns the error for a damaged file, with what's wrong with it.
    pub(crate) fn malformed(reason: impl Into<Cow<'static, str>>) -> Self {
        Self::Malformed(reason.into())
    }

    /// Returns the load's error for `image`.
    pub(crate) fn at(self, image: ImageId) -> TextureLoadError {
        match self {
            Self::Unsupported(reason) => TextureLoadError::Unsupported { image, reason },
            Self::Malformed(reason) => TextureLoadError::Malformed { image, reason },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_images_error_names_it_by_its_place_and_path() {
        let by_path = ImageId { index: 1, path: Some("/data/door.png".into()) };
        let error = ImageError::malformed("it ends early").at(by_path);
        assert_eq!(error.to_string(), "image 1 (/data/door.png) is damaged: it ends early");

        let by_bytes = ImageId { index: 0, path: None };
        let error = ImageError::Unsupported(UnsupportedReason::Unrecognized(b"<html>\n".to_vec())).at(by_bytes);
        assert_eq!(
            error.to_string(),
            r#"image 0 isn't supported: its format isn't one GEEB reads; it starts with "<html>\n""#
        );
    }
}
