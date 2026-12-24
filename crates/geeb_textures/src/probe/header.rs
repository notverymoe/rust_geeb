//! What a probe finds out about an image.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageHeaderInfo {
    pub kind: ImageKind,
    /// The width as stored, before `orientation` is applied.
    pub width: u32,
    /// The height as stored, before `orientation` is applied.
    pub height: u32,
    pub orientation: Orientation,
    pub channels: Channels,
    pub encoding: Encoding,
    /// Whether colour is already multiplied by alpha, which a load never undoes.
    pub is_premultiplied: bool,
    pub is_animated: bool,
    /// Whether the file says it's a cubemap, or `None` if its format can't say, which leaves its shape
    /// to go by. When it's `Some(true)`, the width and height are one face's.
    pub is_cubemap: Option<bool>,
    /// How many mip levels the file holds that fit wgpu's mip chain, the full-size one included.
    pub mip_levels: u32,
    /// How each mip level is compressed on top of its pixel format, which only KTX2 does.
    pub supercompression: Option<Supercompression>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageKind {
    Png,
    Jpeg,
    WebP,
    JpegXl,
    OpenExr,
    Ktx2,
    Radiance,
}

impl fmt::Display for ImageKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::WebP => "WebP",
            Self::JpegXl => "JPEG XL",
            Self::OpenExr => "OpenEXR",
            Self::Ktx2 => "KTX2",
            Self::Radiance => "Radiance HDR",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    /// Pixels, which can be converted to any format.
    Pixels { bits_per_channel: u8, sample_type: SampleType, channel_order: ChannelOrder },
    /// Basis Universal blocks, which can only be transcoded.
    Basis(BasisKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BasisKind {
    Etc1s,
    Uastc,
    UastcHdr,
}

impl fmt::Display for BasisKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Etc1s => "ETC1S",
            Self::Uastc => "UASTC",
            Self::UastcHdr => "UASTC HDR",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SampleType {
    Uint,
    Float,
}

/// How the pixels a decoder gives have to be turned for the image to be upright.
///
/// These are Exif's eight cases. The last four swap the width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Orientation {
    Upright,
    /// Mirrored left to right.
    FlipX,
    Rotate180,
    /// Mirrored top to bottom.
    FlipY,
    /// Mirrored along the diagonal from the top left.
    Transpose,
    /// Turned a quarter clockwise.
    Rotate90,
    /// Mirrored along the diagonal from the top right.
    Transverse,
    /// Turned a quarter anticlockwise.
    Rotate270,
}

/// What an image's channels are. An image with a single colour channel is grey, whatever the file calls
/// that channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channels {
    Grey,
    GreyAlpha,
    Rg,
    Rgb,
    Rgba,
}

impl Channels {
    /// Returns a grey or RGB image's channels, with or without alpha.
    pub(crate) const fn new(is_grey: bool, has_alpha: bool) -> Self {
        match (is_grey, has_alpha) {
            (true, false) => Self::Grey,
            (true, true) => Self::GreyAlpha,
            (false, false) => Self::Rgb,
            (false, true) => Self::Rgba,
        }
    }

    #[must_use]
    pub(crate) const fn alpha(self) -> bool {
        matches!(self, Channels::GreyAlpha | Channels::Rgba)
    }
}

/// The order colour channels are stored in. Alpha comes last in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChannelOrder {
    Rgb,
    Bgr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Supercompression {
    Zstd,
    Zlib,
}
