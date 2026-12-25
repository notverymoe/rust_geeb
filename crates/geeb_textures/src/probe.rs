//! Finds out what an image is from its file's header: its size, its channels and how they're stored, without
//! decoding any pixels.
//!
//! Each format has a module, which describes its file's structure. One whose feature is off is replaced by a
//! stub, so the format is still recognised and the error can name the feature.

#![cfg_attr(
    not(all(
        feature = "png",
        feature = "webp",
        feature = "ktx2",
        feature = "jxl",
        feature = "exr",
        feature = "jpeg",
        feature = "radiance"
    )),
    allow(dead_code, unused_imports, reason = "some values only come from formats that are off")
)]

mod header;
mod transfer;

pub use header::{BasisKind, ImageKind};
pub(crate) use header::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, Orientation, PixelEncoding, SampleType, Supercompression,
};
pub use transfer::TransferFunction;

use super::error::{ImageError, UnsupportedReason};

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
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => webp::probe(data),
            [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, ..] => png::probe(data),
            [0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A, ..] => ktx2::probe(data),
            [0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A, ..] => jxl::probe(data),
            [b'#', b'?', b'R', b'A', b'D', b'I', b'A', b'N', b'C', b'E', ..] => radiance::probe(data),
            [b'#', b'?', b'R', b'G', b'B', b'E', ..] => radiance::probe(data),
            [0x76, 0x2F, 0x31, 0x01, ..] => exr::probe(data),
            [0xFF, 0xD8, 0xFF, ..] => jpeg::probe(data),
            [0xFF, 0x0A, ..] => jxl::probe(data),
            _ => Err(ImageError::Unsupported(UnsupportedReason::Unrecognized(data[..data.len().min(16)].to_vec()))),
            // Least confidence
        }
    }
}

#[allow(unused_macros, reason = "unsupported_impl is used when feature are disabled")]
macro_rules! unsupported_impl {
    ($ident:ident, $kind:ident, $feature:literal) => {
        mod $ident {
            use super::*;
            pub(crate) const fn probe(_data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
                Err(ImageError::Unsupported(UnsupportedReason::FeatureDisabled {
                    kind: ImageKind::$kind,
                    feature: $feature,
                }))
            }
        }
    };
}

#[cfg(any(feature = "jpeg", feature = "png", feature = "webp"))]
mod exif;

#[cfg(feature = "webp")]
pub(crate) mod webp;

#[cfg(not(feature = "webp"))]
unsupported_impl!(webp, WebP, "webp");

#[cfg(feature = "png")]
mod png;

#[cfg(not(feature = "png"))]
unsupported_impl!(png, Png, "png");

#[cfg(feature = "jxl")]
pub(crate) mod jxl;

#[cfg(not(feature = "jxl"))]
unsupported_impl!(jxl, JpegXl, "jxl");

#[cfg(feature = "ktx2")]
pub(crate) mod ktx2;

#[cfg(not(feature = "ktx2"))]
unsupported_impl!(ktx2, Ktx2, "ktx2");

#[cfg(feature = "exr")]
pub(crate) mod exr;

#[cfg(not(feature = "exr"))]
unsupported_impl!(exr, OpenExr, "exr");

#[cfg(feature = "jpeg")]
pub(crate) mod jpeg;

#[cfg(not(feature = "jpeg"))]
unsupported_impl!(jpeg, Jpeg, "jpeg");

#[cfg(feature = "radiance")]
pub(crate) mod radiance;

#[cfg(not(feature = "radiance"))]
unsupported_impl!(radiance, Radiance, "radiance");

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_signature_reaches_its_format_even_when_its_feature_is_off() {
        // Nothing follows the signatures, so a format that's on finds its file cut short.
        for (signature, format, name, is_on) in [
            (b"RIFF\0\0\0\0WEBP".as_slice(), ImageKind::WebP, "webp", cfg!(feature = "webp")),
            (b"\x89PNG\r\n\x1A\n", ImageKind::Png, "png", cfg!(feature = "png")),
            (b"\xABKTX 20\xBB\r\n\x1A\n", ImageKind::Ktx2, "ktx2", cfg!(feature = "ktx2")),
            (b"\0\0\0\x0CJXL \r\n\x87\n", ImageKind::JpegXl, "jxl", cfg!(feature = "jxl")),
            (b"\xFF\x0A", ImageKind::JpegXl, "jxl", cfg!(feature = "jxl")),
            (b"\x76\x2F\x31\x01", ImageKind::OpenExr, "exr", cfg!(feature = "exr")),
            (b"\xFF\xD8\xFF", ImageKind::Jpeg, "jpeg", cfg!(feature = "jpeg")),
            (b"#?RADIANCE", ImageKind::Radiance, "radiance", cfg!(feature = "radiance")),
            (b"#?RGBE", ImageKind::Radiance, "radiance", cfg!(feature = "radiance")),
        ] {
            match ImageHeaderInfo::probe(signature) {
                Err(ImageError::Malformed(_)) => assert!(is_on, "{format}"),
                Err(ImageError::Unsupported(UnsupportedReason::FeatureDisabled { kind, feature })) => {
                    assert!(!is_on, "{format}");
                    assert_eq!((kind, feature), (format, name));
                }
                other => panic!("{format}: {other:?}"),
            }
        }
    }

    #[test]
    fn unknown_data_is_unrecognized_and_its_start_kept() {
        let start = |data: &[u8]| match ImageHeaderInfo::probe(data) {
            Err(ImageError::Unsupported(UnsupportedReason::Unrecognized(start))) => start,
            other => panic!("{other:?}"),
        };
        assert_eq!(start(b""), b"");
        assert_eq!(start(b"RIFF\0\0\0\0WAVE"), b"RIFF\0\0\0\0WAVE");
        assert_eq!(start(b"<!DOCTYPE html><html></html>"), b"<!DOCTYPE html><");
    }
}
