//! Turns an image's file into pixels. Each format has a module.

#[cfg(feature = "radiance")]
use super::error::ImageError;

#[cfg(feature = "radiance")]
pub(crate) mod radiance;
