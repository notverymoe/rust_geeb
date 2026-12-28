//! Turns an image's file into the texture's pixels, or for Basis Universal, its compressed blocks. Each format has a
//! module.

#[cfg(feature = "radiance")]
pub(crate) mod fmt_radiance;

#[cfg(feature = "png")]
pub(crate) mod fmt_png;

#[cfg(feature = "jpeg")]
pub(crate) mod fmt_jpeg;

#[cfg(feature = "webp")]
pub(crate) mod fmt_webp;

#[cfg(feature = "ktx2")]
pub(crate) mod fmt_ktx2;

#[cfg(feature = "jxl")]
pub(crate) mod fmt_jxl;

#[cfg(feature = "exr")]
pub(crate) mod fmt_exr;

#[cfg(feature = "basisu")]
pub(crate) mod fmt_ktx2_basisu;

pub(crate) mod placement;

pub(crate) mod util;
