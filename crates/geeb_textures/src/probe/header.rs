//! What a probe finds out about an image.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageHeaderInfo {
    pub kind: ImageKind,
    /// The width as stored, before `orientation` is applied. If `depth` is more than 1, it's one image's.
    pub width: u32,
    /// The height as stored, before `orientation` is applied. If `depth` is more than 1, it's one image's.
    pub height: u32,
    /// How many images of that size the file holds, one after another in each mip level. They can be an array's
    /// layers, a cubemap's faces or a 3D texture's slices, which are stored the same way, so the target decides
    /// which they're loaded as. Only KTX2 can have more than 1.
    pub depth: u32,
    pub orientation: Orientation,
    pub channels: Channels,
    pub encoding: Encoding,
    /// Whether colour is already multiplied by alpha, which a load never undoes.
    pub is_premultiplied: bool,
    pub is_animated: bool,
    /// How many mip levels the file holds that fit wgpu's mip chain, the full-size one included.
    pub mip_levels: u32,
    /// Whether `depth` halves with each mip level, as a 3D texture's does, or stays the same, as layers do. With
    /// more than one level, only a target that does the same can take them all.
    pub mips_halve_depth: bool,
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
    Pixels(PixelEncoding),
    /// Basis Universal blocks, which can only be transcoded.
    Basis(BasisKind),
}

impl Encoding {
    pub fn try_into_pixels(self) -> Option<PixelEncoding> {
        let Encoding::Pixels(v) = self else {
            return None;
        };
        Some(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelEncoding {
    pub(crate) bits_per_channel: u8,
    pub(crate) sample_type: SampleType,
    pub(crate) channel_order: ChannelOrder,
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

impl ImageHeaderInfo {
    /// Returns the width and height once the orientation is applied.
    pub(crate) const fn upright_size(&self) -> [u32; 2] {
        match self.orientation {
            Orientation::Upright | Orientation::FlipX | Orientation::Rotate180 | Orientation::FlipY => {
                [self.width, self.height]
            }
            Orientation::Transpose | Orientation::Rotate90 | Orientation::Transverse | Orientation::Rotate270 => {
                [self.height, self.width]
            }
        }
    }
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
    /// Returns how many there are.
    pub(crate) const fn count(self) -> u32 {
        match self {
            Self::Grey => 1,
            Self::GreyAlpha | Self::Rg => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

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
