use crate::load::{Target, Tiling};

/// The kind of texture a compressed file is loaded for. Its width and height have to be multiples of 4 for
/// any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressedTarget {
    /// Takes a single image.
    D2,
    /// Takes one or more images of the same size, each a layer, as the file stores them. Unlike [`Target::D2Array`], it
    /// can't cut them out of a sheet. A cubemap gives six, one for each face, and an array of cubemaps gives each
    /// cubemap's six in turn.
    D2Array,
    /// Takes six square images, in the order of WebGPU's faces: +X, -X, +Y, -Y, +Z, -Z. Unlike
    /// [`Target::Cubemap`], it can't cut them out of one image.
    Cubemap,
}

impl From<CompressedTarget> for Target {
    fn from(target: CompressedTarget) -> Self {
        match target {
            CompressedTarget::D2 => Target::D2,
            CompressedTarget::D2Array => Target::D2Array(Tiling::NONE),
            CompressedTarget::Cubemap => Target::Cubemap,
        }
    }
}
