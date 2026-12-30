//! Turns an image's file into the texture's pixels. Each format has a module, but for KTX2, which has all of its code in
//! `crate::ktx2`.

#[cfg(feature = "radiance")]
pub(crate) mod fmt_radiance;

#[cfg(feature = "png")]
pub(crate) mod fmt_png;

#[cfg(feature = "jpeg")]
pub(crate) mod fmt_jpeg;

#[cfg(feature = "webp")]
pub(crate) mod fmt_webp;

#[cfg(feature = "jxl")]
pub(crate) mod fmt_jxl;

#[cfg(feature = "exr")]
pub(crate) mod fmt_exr;

pub(crate) mod placement;

pub(crate) mod util;
