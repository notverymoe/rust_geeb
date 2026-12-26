//! Turns an image's file into pixels. Each format has a module.

#[cfg(any(
    feature = "exr",
    feature = "jpeg",
    feature = "jxl",
    feature = "ktx2",
    feature = "png",
    feature = "radiance",
    feature = "webp"
))]
use super::error::ImageError;
use super::{
    load::{Format, TexMap, TexMapRgba},
    probe::{ChannelOrder, Channels, Orientation},
};

#[cfg(feature = "radiance")]
pub(crate) mod radiance;

#[cfg(feature = "png")]
pub(crate) mod png;

#[cfg(feature = "jpeg")]
pub(crate) mod jpeg;

#[cfg(feature = "webp")]
pub(crate) mod webp;

#[cfg(feature = "ktx2")]
pub(crate) mod ktx2;

#[cfg(feature = "jxl")]
pub(crate) mod jxl;

#[cfg(feature = "exr")]
pub(crate) mod exr;

pub(crate) mod placement;

pub(crate) mod util;
