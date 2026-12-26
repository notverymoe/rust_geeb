//! Loads images into textures, from PNG, JPEG, WebP, JPEG XL, `OpenEXR`, Radiance and KTX2 files.
//!
//! [`load`] takes a [`TextureLoadDescriptor`], which names the images, the [`Target`] they're loaded for and the
//! [`Format`] of the texture. The format's channel mapping says which image fills each channel, so several can be
//! packed into one texture. What comes back is ready for wgpu: every layer and mip level in one tightly packed
//! buffer, which [`TextureData::read`] gives.
//!
//! It's an async function to await in a job, and yields as it decodes. Each format has a Cargo feature. One that's
//! off is still recognised, and its error names the feature.

#![forbid(unsafe_code)]

mod decode;
mod error;
mod limits;
mod load;
mod probe;
mod web;

pub use error::{ImageId, InvalidRequestReason, ShapeProblem, TextureLoadError, UnsupportedReason};
pub use limits::{CompressionSupport, Limits};
pub use load::{
    AlphaMode, CompressedFormat, CompressedLoadDescriptor, CompressedTarget, Format, ImageSource, Target, TexMap,
    TexMapR, TexMapRg, TexMapRgba, TextureData, TextureLoad, TextureLoadDescriptor, Tiling, load, load_compressed,
};
pub use probe::{BasisKind, ImageKind, TransferFunction};
