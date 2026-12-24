#![forbid(unsafe_code)]
#![allow(missing_docs)]
// #![allow(clippy::missing_const_for_fn)]
// #![allow(clippy::unused_async)]
// #![allow(unreachable_pub)]
// #![allow(dead_code)]

mod decode;
mod error;
mod limits;
mod load;
mod probe;

pub use error::{ImageId, InvalidRequestReason, ShapeProblem, TextureLoadError, UnsupportedReason};
pub use limits::{CompressionSupport, Limits};
pub use load::{
    AlphaMode, Format, ImageSource, Target, TexMap, TexMapR, TexMapRg, TexMapRgba, TextureData, TextureLoad,
    TextureLoadDescriptor, Tiling, load,
};
pub use probe::{BasisKind, ImageKind};
