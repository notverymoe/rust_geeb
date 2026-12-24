use super::AlphaMode;

pub struct TextureLoad {
    pub format: wgpu::TextureFormat,
    /// Whether colour is multiplied by alpha. An opaque texture is both, and has whichever the load asked for.
    pub alpha_mode: AlphaMode,
    pub data: TextureData,
}

pub enum TextureData {
    Bytes(Box<[u8]>),
}
