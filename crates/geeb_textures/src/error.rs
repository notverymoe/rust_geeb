//! The errors a texture load reports, by what a cart would do about them.

use std::{borrow::Cow, fmt};

use geeb_core_files::{FilesError, path::PathBuf};

use crate::{
    load::{AlphaMode, Target},
    probe::{BasisKind, ImageKind, TransferFunction},
};

/// Why a texture couldn't be loaded, by what a cart would do about it: fix its request, treat the file as
/// missing, export the image another way, or replace it.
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

    /// Its texture, or decoding an image for it, takes this many bytes, which is more than the platform can allocate. It
    /// only happens where a byte limit was raised past that, which on web is 2 GiB.
    #[error("it needs {0} bytes at once, which is more than this platform can allocate")]
    TooLarge(u64),

    /// It was given this many images, and a load takes one to four.
    #[error("it was given {0} images, and a load takes 1 to 4")]
    ImageCount(usize),

    /// The load's [`Limits`](crate::Limits) have no complete family of compressed formats. Every WebGPU adapter offers
    /// one, so the device was made without asking for it.
    #[error("a compressed texture needs a device with BC turned on, or both ETC2 and ASTC, and this one has neither")]
    NoCompressedFormats,

    /// The fallback of a compressed load makes another kind of texture, so what binds one couldn't bind the other.
    #[error("the compressed file makes {compressed}, but its fallback makes {fallback}")]
    FallbackTarget {
        /// What the compressed file makes.
        compressed: Target,

        /// What the fallback makes.
        fallback: Target,
    },
}

/// What about an image isn't supported.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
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
    BasisEncoding(BasisKind),

    /// It's plain pixels, in a file of this format, and a compressed load only takes Basis Universal.
    #[error("it's plain pixels ({0}), which can't be loaded as compressed GPU data; `load` takes them")]
    PixelEncoding(ImageKind),

    /// It's an animation, and a texture holds a single image.
    #[error("it's animated, and a load takes still images only")]
    Animated,

    /// Its shape can't make the texture the load asked for.
    #[error("it's {}, but {problem}", dimensions(size))]
    WrongShape {
        /// The image's width and height, once it's upright, and how many of that size the file holds.
        size: [u32; 3],

        /// What's wrong with it.
        problem: ShapeProblem,
    },

    /// It would make a texture over the load's limits.
    #[error(
        "it makes {target} of {}×{}×{}, and the limit is {}×{}×{}{}",
        size[0], size[1], size[2], limit[0], limit[1], limit[2],
        if matches!(target, Target::D2Array(_) | Target::D3(_)) { "; try splitting its layers across several images" } else { "" }
    )]
    TooLarge {
        /// The kind of texture.
        target: Target,

        /// The texture's width, height, and depth or layers.
        size: [u64; 3],

        /// The largest it can have.
        limit: [u32; 3],
    },

    /// Its channels have more bits than the load's 8-bit format can hold.
    #[error("it has {bits_per_channel} bits per channel, and the load's format has 8")]
    TooPrecise {
        /// How many bits each channel has.
        bits_per_channel: u8,
    },

    /// It's HDR, and a compressed load asked for one channel, two, or sRGB. There's no such HDR format.
    #[error("it's HDR, which a compressed load only takes as `Rgba`")]
    HdrNotRgba,

    /// It isn't the size of the first image, so they can't be packed together.
    #[error(
        "it's {}, and image 0 is {}, but packed images have to be the same size",
        dimensions(size),
        dimensions(first)
    )]
    DifferentSize {
        /// This image's width and height, once it's upright, and how many of that size the file holds.
        size: [u32; 3],

        /// The first image's.
        first: [u32; 3],
    },

    /// It gives another number of mip levels than the first image, so they can't be packed together.
    #[error("it gives {levels} mip level{}, and image 0 gives {first}", if *levels == 1 { "" } else { "s" })]
    DifferentMips {
        /// How many this image gives.
        levels: u32,

        /// How many the first image gives.
        first: u32,
    },

    /// The texture would take more memory than the load allows, all its mip levels included.
    #[error(
        "it makes a texture of {bytes} bytes, and the limit is {limit}; \
         `Limits::with_max_texture_bytes` changes it"
    )]
    TooManyBytes {
        /// How many it would take.
        bytes: u64,

        /// The most the load allows.
        limit: u64,
    },

    /// Decoding it takes more memory on top of the texture than the load allows, however little of it the texture takes.
    /// WebP, JPEG XL, and progressive or multi-scan JPEG are decoded whole, and the rest a row or a block at a time.
    #[error(
        "decoding it takes about {bytes} bytes besides the texture, and the limit is {limit}; \
         `Limits::with_max_transient_bytes` changes it"
    )]
    TooManyTransientBytes {
        /// About how many it takes.
        bytes: u64,

        /// The most the load allows.
        limit: u64,
    },

    /// Its colour has this alpha mode, and the load asked for the other.
    #[error("{}", match .0 {
        AlphaMode::Straight => "its colour is straight, and the load only takes premultiplied",
        AlphaMode::Premultiplied => {
            "its colour is premultiplied by its alpha, and the load only takes straight; \
             `with_alpha_mode(None)` takes either"
        }
    })]
    AlphaMode(AlphaMode),

    /// It says its colour has another transfer function than the load asked for.
    #[error("its colour is {found}, and the load only takes {required}; `with_transfer_function(None)` takes any")]
    TransferFunction {
        /// What the file says.
        found: TransferFunction,

        /// What the load asked for.
        required: TransferFunction,
    },

    /// The browser decoded it, but couldn't give its pixels, for this reason.
    #[error(
        "the browser decoded it but couldn't give its pixels: {0}; \
         `TextureLoadDescriptor::with_browser_decoding(false)` leaves the browser out of it"
    )]
    BrowserRead(String),

    /// Its format is supported, but not something this file uses.
    #[error("{0}")]
    Contents(Cow<'static, str>),
}

/// Returns an image's size as text, with how many of that size the file holds if it's more than one.
fn dimensions([width, height, depth]: &[u32; 3]) -> String {
    if *depth > 1 { format!("{width}×{height}×{depth}") } else { format!("{width}×{height}") }
}

/// Why an image's shape can't make the texture a load asked for.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ShapeProblem {
    /// The file holds several images, and a 2D texture is one.
    #[error("a 2D texture takes a single image")]
    SeveralImages,

    /// It isn't six square faces.
    #[error("a cubemap takes six square images, or one shaped 6:1, 1:6, 3:2 or 2:3")]
    NotCubemap,

    /// A compressed cubemap was asked for, and the file doesn't hold six square images. Blocks aren't cut up, so one
    /// image with every face in it can't be used.
    #[error("a compressed cubemap takes six square images, stored one by one")]
    NotSixFaces,

    /// A side isn't a whole number of blocks, which GPUs need of a compressed texture's largest level.
    #[error("a compressed texture's width and height have to be multiples of 4")]
    PartialBlocks,

    /// The file already holds its layers one by one, and the load asked for one image to be cut into them.
    #[error("it already holds separate layers, so it can't be cut into tiles")]
    AlreadyLayers,

    /// No grid of this many tiles, in this shape, fills it.
    #[error(
        "no grid of {count} tiles of {}:{} fills it{}",
        aspect[0], aspect[1], if *is_relaxed { ", with less than a row of blanks" } else { " exactly" }
    )]
    NoGrid {
        /// How many tiles the load asked for.
        count: u32,

        /// The ratio of a tile's width to its height.
        aspect: [u32; 2],

        /// Whether blanks after the last tile were allowed.
        is_relaxed: bool,
    },

    /// It can't be cut into this many rows of whole tiles.
    #[error("it doesn't divide evenly into {rows} rows of {}:{} tiles", aspect[0], aspect[1])]
    UnevenRows {
        /// How many rows the load asked for.
        rows: u32,

        /// The ratio of a tile's width to its height.
        aspect: [u32; 2],
    },

    /// It can't be cut into this many columns of whole tiles.
    #[error("it doesn't divide evenly into {columns} columns of {}:{} tiles", aspect[0], aspect[1])]
    UnevenColumns {
        /// How many columns the load asked for.
        columns: u32,

        /// The ratio of a tile's width to its height.
        aspect: [u32; 2],
    },

    /// Tiles of this size don't fill it exactly.
    #[error("tiles of {}×{} don't fit it exactly", tile[0], tile[1])]
    UnevenTiles {
        /// The tiles' width and height.
        tile: [u32; 2],
    },

    /// It doesn't have as many layers as the load needs.
    #[error("it has {found} layer{}, and the load needs {needed}", if *found == 1 { "" } else { "s" })]
    TooFewLayers {
        /// How many it has.
        found: u64,

        /// How many are needed.
        needed: u32,
    },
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
    use crate::load::Tiling;

    #[test]
    fn size_and_shape_errors_say_what_is_wrong() {
        let shape = |size, problem| UnsupportedReason::WrongShape { size, problem }.to_string();
        assert_eq!(
            shape([8, 8, 3], ShapeProblem::NotCubemap),
            "it's 8×8×3, but a cubemap takes six square images, or one shaped 6:1, 1:6, 3:2 or 2:3"
        );
        assert_eq!(
            shape([320, 320, 1], ShapeProblem::NoGrid { count: 24, aspect: [1, 1], is_relaxed: false }),
            "it's 320×320, but no grid of 24 tiles of 1:1 fills it exactly"
        );

        assert_eq!(
            shape([64, 64, 1], ShapeProblem::TooFewLayers { found: 1, needed: 16 }),
            "it's 64×64, but it has 1 layer, and the load needs 16"
        );

        let target = Target::D2Array(Tiling::tiles_of_size(8, 8));
        let error = UnsupportedReason::TooLarge { target, size: [8, 8, 300], limit: [8192, 8192, 256] };
        let expected = "it makes a 2D array of 8×8×300, and the limit is 8192×8192×256; \
                        try splitting its layers across several images";
        assert_eq!(error.to_string(), expected);
    }

    #[test]
    fn errors_between_images_compare_them_with_the_first() {
        let error = UnsupportedReason::DifferentSize { size: [64, 64, 1], first: [128, 128, 1] };
        let expected = "it's 64×64, and image 0 is 128×128, but packed images have to be the same size";
        assert_eq!(error.to_string(), expected);
        let error = UnsupportedReason::DifferentMips { levels: 1, first: 7 };
        assert_eq!(error.to_string(), "it gives 1 mip level, and image 0 gives 7");
    }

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

    #[test]
    fn format_errors_name_the_format() {
        let error = UnsupportedReason::FeatureDisabled { kind: ImageKind::JpegXl, feature: "jxl" };
        assert_eq!(error.to_string(), "it's JPEG XL, and the `jxl` feature of `geeb-textures` is off");
        let error = UnsupportedReason::BasisEncoding(BasisKind::UastcHdr);
        assert_eq!(error.to_string(), "it's Basis Universal (UASTC HDR), which can't be loaded as pixels");
        let error = UnsupportedReason::PixelEncoding(ImageKind::Ktx2);
        let expected = "it's plain pixels (KTX2), which can't be loaded as compressed GPU data; `load` takes them";
        assert_eq!(error.to_string(), expected);
        let (found, required) = (TransferFunction::Pq, TransferFunction::Srgb);
        let expected = "its colour is PQ, and the load only takes sRGB; `with_transfer_function(None)` takes any";
        assert_eq!(UnsupportedReason::TransferFunction { found, required }.to_string(), expected);
    }
}
