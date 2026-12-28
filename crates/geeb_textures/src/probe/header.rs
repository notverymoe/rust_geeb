//! What a probe finds out about an image.

use std::fmt;

use super::{TransferFunction, fmt_exr, fmt_jpeg, fmt_jxl, fmt_ktx2, fmt_png, fmt_radiance, fmt_webp};

use crate::error::{ImageError, UnsupportedReason};

#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// What the values a decode gives stand for, or `None` if the file doesn't say. An ICC profile isn't read.
    pub transfer_function: Option<TransferFunction>,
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

    /// About how many bytes a decode takes on top of the file and the texture. It's a row or a block where the format is
    /// read in those, however large the image, and all of the image where it isn't.
    pub transient_bytes: u64,
}

impl ImageHeaderInfo {
    pub(crate) fn probe(data: &[u8]) -> Result<Self, ImageError> {
        // Matches based on the expected start of each file, so-called
        // "magic" numbers. Ordered from highest complexity/length to
        // lowest. Currently doesn't matter, but if we end up with formats
        // with the same first few bytes, it'll help resolve the most likely.
        // At some point we may need extra information like the extension,
        // mime type or to exclude and retry. This works for the current plan.
        match data {
            // Most confidence
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => fmt_webp::probe(data),
            [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, ..] => fmt_png::probe(data),
            [0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A, ..] => fmt_ktx2::probe(data),
            [0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A, ..] => fmt_jxl::probe(data),
            [b'#', b'?', b'R', b'A', b'D', b'I', b'A', b'N', b'C', b'E', ..] => fmt_radiance::probe(data),
            [b'#', b'?', b'R', b'G', b'B', b'E', ..] => fmt_radiance::probe(data),
            [0x76, 0x2F, 0x31, 0x01, ..] => fmt_exr::probe(data),
            [0xFF, 0xD8, 0xFF, ..] => fmt_jpeg::probe(data),
            [0xFF, 0x0A, ..] => fmt_jxl::probe(data),
            _ => Err(ImageError::Unsupported(UnsupportedReason::Unrecognized(data[..data.len().min(16)].to_vec()))),
            // Least confidence
        }
    }
}

/// An image's file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageKind {
    /// PNG.
    Png,

    /// JPEG.
    Jpeg,

    /// WebP, lossy or lossless.
    WebP,

    /// JPEG XL.
    JpegXl,

    /// `OpenEXR`.
    OpenExr,

    /// KTX2, whether it holds pixels or Basis Universal.
    Ktx2,

    /// Radiance HDR, usually `.hdr`.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PixelEncoding {
    pub(crate) bits_per_channel: u8,
    pub(crate) sample_type: SampleType,
    pub(crate) channel_order: ChannelOrder,
}

/// A kind of Basis Universal, which is transcoded to whichever compressed format the GPU has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BasisKind {
    /// The smaller and lower quality of the two for ordinary colour.
    Etc1s,

    /// The larger and higher quality of the two.
    Uastc,

    /// UASTC for HDR colour, which has no alpha.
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
    /// Returns how large a row is at most, which is as 32-bit floats, for the formats that only need one at a time.
    pub(crate) fn row_bytes(width: u32, channels: Channels) -> u64 {
        u64::from(width) * u64::from(channels.count()) * 4
    }

    /// Returns how the pixels are stored.
    ///
    /// # Panics
    ///
    /// If it's Basis Universal, which a load of pixels rejects before it decodes anything.
    pub(crate) fn pixels(&self) -> PixelEncoding {
        match self.encoding {
            Encoding::Pixels(pixels) => pixels,
            Encoding::Basis(kind) => unreachable!("a load rejects {kind} files"),
        }
    }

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
/// These are Exif's eight cases, which JPEG, PNG and WebP files give directly. KTX2's `KTXorientation` and the order of
/// the axes in a Radiance file are read into the same ones, and other formats are always upright. The last four swap the
/// width and height.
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

    /// Returns whether a Basis file with these channels has anything where alpha goes, which is alpha itself or the
    /// second of two channels.
    #[cfg(feature = "ktx2")]
    pub(crate) const fn uses_basis_alpha(self) -> bool {
        matches!(self, Channels::GreyAlpha | Channels::Rg | Channels::Rgba)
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
