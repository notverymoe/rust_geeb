//! Finds out what an image is from its file's header: its size, its channels and how they're stored, without
//! decoding any pixels.
//!
//! Each format has a module, which describes its file's structure, and KTX2's is `crate::ktx2`. One whose feature is off
//! is replaced by a stub, so the format is still recognised and the error can name the feature.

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

pub(crate) use header::{
    ChannelOrder, Channels, Encoding, ImageHeaderInfo, Orientation, PixelEncoding, SampleType, Supercompression,
};

pub use header::{BasisKind, ImageKind};
pub use transfer::TransferFunction;

/// Stands in for a format's module when its feature is off.
macro_rules! stub {
    ($ident:ident, $kind:ident, $feature:literal) => {
        #[cfg(not(feature = $feature))]
        pub(crate) mod $ident {
            use crate::error::{ImageError, UnsupportedReason};

            use super::{ImageHeaderInfo, ImageKind};

            pub(crate) const fn probe(_data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
                Err(ImageError::Unsupported(UnsupportedReason::FeatureDisabled {
                    kind: ImageKind::$kind,
                    feature: $feature,
                }))
            }
        }
    };
}

macro_rules! feature_module_or_stub {
    ($ident:ident, $kind:ident, $feature:literal) => {
        #[cfg(feature = $feature)]
        pub(crate) mod $ident;

        stub!($ident, $kind, $feature);
    };
}

#[cfg(any(feature = "jpeg", feature = "png", feature = "webp"))]
mod exif;

feature_module_or_stub!(fmt_webp, WebP, "webp");
feature_module_or_stub!(fmt_png, Png, "png");
feature_module_or_stub!(fmt_jxl, JpegXl, "jxl");
feature_module_or_stub!(fmt_exr, OpenExr, "exr");
feature_module_or_stub!(fmt_jpeg, Jpeg, "jpeg");
feature_module_or_stub!(fmt_radiance, Radiance, "radiance");

// All of KTX2's code is in a module of its own.
#[cfg(feature = "ktx2")]
use crate::ktx2::probe as fmt_ktx2;
stub!(fmt_ktx2, Ktx2, "ktx2");

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{ImageError, UnsupportedReason};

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
