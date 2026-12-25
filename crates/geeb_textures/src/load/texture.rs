use super::{AlphaMode, Target, TransferFunction};

/// A loaded texture, with what's needed to create and fill it in wgpu.
pub struct TextureLoad {
    /// The texture's format, which is the one the load asked for.
    pub format: wgpu::TextureFormat,

    /// The kind of texture the load asked for.
    pub target: Target,

    /// The width, height, and depth or layers of the largest mip level.
    pub size: [u32; 3],

    /// How many mip levels there are, the largest included.
    pub mip_levels: u32,

    /// Whether colour is multiplied by alpha. An opaque texture is both, and has whichever the load asked for.
    pub alpha_mode: AlphaMode,

    /// What the images say their colour values stand for, or `None` if they don't say or don't agree. It's what the
    /// load asked for if it did.
    pub transfer_function: Option<TransferFunction>,

    /// The columns and rows of tiles in the image, faces of a cubemap included, or `[1, 1]` if it isn't a sheet.
    /// The tile at a column and row is layer `row * columns + column`, or stays there in a 2D sheet.
    pub grid: [u32; 2],

    /// The texture's pixels.
    pub data: TextureData,
}

/// A texture's pixels, tightly packed in wgpu's `MipMajor` order: mip levels one after another, largest first, and
/// within each level its layers or slices.
pub enum TextureData {
    /// In memory. Samples are little-endian.
    Bytes(Box<[u8]>),
}
