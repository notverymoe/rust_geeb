//! Loads images into textures, from PNG, JPEG, WebP, JPEG XL, `OpenEXR`, Radiance and KTX2 files.
//!
//! [`load`] takes a [`TextureLoadDescriptor`], which names the images, the [`Target`] they're loaded for and the
//! [`Format`] of the texture. The format's channel mapping says which image fills each channel, so several can be
//! packed into one texture. What comes back is ready for wgpu: every layer and mip level in one tightly packed
//! buffer, which [`TextureLoad::into_upload`] sends to the GPU over as many frames as it takes.
//!
//! [`load_compressed`] takes a KTX2 file of Basis Universal instead, and gives a texture in whichever compressed format
//! the device takes. [`load_compressed_or`] loads another texture where that file is missing, such as the images it's
//! made from. [`load_streamed`] and [`load_streamed_or`] do the same, but hand the texture over once its small mip
//! levels are there, and load the rest after. They need the `basisu` feature.
//!
//! The first three are async functions to await in a job. The streamed ones return a [`TextureStream`] to take the
//! texture from, and a future to run as a job of its own. All yield as they decode.
//!
//! Each format has a Cargo feature. One that's off is still recognised, and its error names the feature.

#![forbid(unsafe_code)]

mod decode;
mod error;
#[cfg(feature = "ktx2")]
mod ktx2;
mod limits;
mod load;
mod probe;
#[cfg(test)]
#[allow(dead_code, reason = "which of these are used depends on the features")]
mod testing;
mod web;

pub use error::{ImageId, InvalidRequestReason, ShapeProblem, TextureLoadError, UnsupportedReason};
pub use limits::{CompressionSupport, Limits};
pub use load::{
    AlphaMode, Format, ImageSource, Target, TexMap, TexMapR, TexMapRg, TexMapRgba, TextureLoad, TextureLoadDescriptor,
    Tiling, load,
};

#[cfg(feature = "basisu")]
pub use load::{
    CompressedFormat, CompressedLoadDescriptor, CompressedTarget, StreamedTexture, TextureStream, load_compressed,
    load_compressed_or, load_streamed, load_streamed_or,
};

pub use probe::{BasisKind, ImageKind, TransferFunction};
