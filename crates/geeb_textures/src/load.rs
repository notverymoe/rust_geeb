mod alpha;
mod mapping;
mod prepare;
mod shape;
mod source;
mod texture;
mod tiling;
mod transfer;
mod turn;
mod uncompressed;

pub(crate) use shape::TextureShape;
pub(crate) use source::ImageSources;
pub(crate) use transfer::resolve_transfer_function;

pub(crate) use turn::take_decode_turn;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) use turn::take_read_turn;

pub use alpha::AlphaMode;
pub use mapping::{TexMap, TexMapR, TexMapRg, TexMapRgba};
pub use source::ImageSource;
pub use texture::{TextureData, TextureLoad};
pub use tiling::Tiling;

pub use uncompressed::{Format, Target, TextureLoadDescriptor, load};

#[cfg(feature = "basisu")]
mod compressed;

#[cfg(feature = "basisu")]
pub use compressed::{CompressedFormat, CompressedLoadDescriptor, CompressedTarget, load_compressed};
