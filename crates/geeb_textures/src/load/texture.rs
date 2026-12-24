use super::{AlphaMode, Target};

pub struct TextureLoad {
    pub format: wgpu::TextureFormat,

    pub target: Target,

    /// The width, height, and depth or layers of the largest mip level.
    pub size: [u32; 3],

    /// How many mip levels there are, the largest included.
    pub mip_levels: u32,

    /// Whether colour is multiplied by alpha. An opaque texture is both, and has whichever the load asked for.
    pub alpha_mode: AlphaMode,

    /// The columns and rows of tiles in the image, faces of a cubemap included, or `[1, 1]` if it isn't a sheet.
    /// The tile at a column and row is layer `row * columns + column`, or stays there in a 2D sheet.
    pub grid: [u32; 2],

    pub data: TextureData,
}

pub enum TextureData {
    Bytes(Box<[u8]>),
}
