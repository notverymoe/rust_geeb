//! What a load can make, from the device the texture is for.

bitflags::bitflags! {
    /// The kinds of compressed texture a device takes.
    #[derive(Debug, Clone, Copy)]
    pub struct CompressionSupport: u8 {
        /// BC1 to BC7, which desktop GPUs have.
        const BC   = 1 << 0;
        /// ETC2 and EAC, which mobile GPUs have.
        const ETC2 = 1 << 1;
        /// ASTC without HDR, which newer mobile GPUs have.
        const ASTC = 1 << 2;
    }
}

/// The largest texture a load can make, and the compressed formats it can use. They're checked from the images'
/// headers, before anything is decoded.
///
/// Make it once from the [`wgpu::Device`] and pass a copy to every load. It's plain data because the device can't
/// be sent to a job on web. A dimension that's `None` has no limit.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes a texture can take, all its layers and mip levels included.
    pub max_texture_bytes: u64,

    /// The most bytes that decoding an image can take on top of its file and the texture, until it's done. It's worked
    /// out from the image's header, so it's close rather than exact.
    ///
    /// It counts GEEB's own decoder even where the browser decodes the image, since that may turn it down. So a load
    /// that fits does in every browser.
    pub max_transient_bytes: u64,

    /// The most layers a 2D array can have.
    pub max_texture_array_layers: Option<u32>,

    /// The longest a 1D texture can be.
    pub max_texture_dimension_1d: Option<u32>,

    /// The longest either side of a 2D texture, a layer or a cubemap's face can be.
    pub max_texture_dimension_2d: Option<u32>,

    /// The longest any side of a 3D texture can be.
    pub max_texture_dimension_3d: Option<u32>,

    /// The compressed formats the device takes. A load of pixels doesn't use them.
    pub compressed_formats: CompressionSupport,
}

impl Limits {
    /// The most bytes a texture can take unless a cart changes it: 1 GiB. A web build can address 4 in all, and
    /// allocate 2 at once.
    pub const DEFAULT_MAX_TEXTURE_BYTES: u64 = 1_073_741_824;

    /// The most bytes that decoding an image can take unless a cart changes it: 1 GiB, which leaves a web build half of
    /// its memory with a texture at its limit as well.
    pub const DEFAULT_MAX_TRANSIENT_BYTES: u64 = 1_073_741_824;

    /// Takes the limits off dimensions and layers, for images that stay on the CPU, such as a heightmap read for
    /// collision. The byte limits still apply.
    #[must_use]
    pub const fn with_unlimited_dimensions(self) -> Self {
        Self {
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            ..self
        }
    }

    /// Sets the most bytes a texture can take, all its layers and mip levels included.
    #[must_use]
    pub const fn with_max_texture_bytes(self, max_texture_bytes: u64) -> Self {
        Self { max_texture_bytes, ..self }
    }

    /// Sets the most bytes that decoding an image can take on top of its file and the texture.
    ///
    /// Most formats only need a row or a block, however large the image, packed KTX2 what its packing refers back to, and
    /// ETC1S less than its texture. WebP, JPEG XL and progressive JPEG need the whole image, even if a
    /// [`Tiling`](crate::Tiling) takes its first few tiles, so a large sheet of those can need this raised.
    #[must_use]
    pub const fn with_max_transient_bytes(self, max_transient_bytes: u64) -> Self {
        Self { max_transient_bytes, ..self }
    }
}

impl From<&wgpu::Device> for Limits {
    /// Returns the device's own limits and formats, with the default byte limits.
    fn from(device: &wgpu::Device) -> Self {
        const FEATURE_MAP: [(wgpu::FeaturesWebGPU, CompressionSupport); 3] = [
            (wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_BC, CompressionSupport::BC),
            (wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_ETC2, CompressionSupport::ETC2),
            (wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_ASTC, CompressionSupport::ASTC),
        ];
        let mut compressed_formats = CompressionSupport::empty();
        for (feature, format) in FEATURE_MAP {
            if device.features().features_webgpu.contains(feature) {
                compressed_formats |= format;
            }
        }

        let limits = device.limits();
        Self {
            max_texture_bytes: Self::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Self::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: Some(limits.max_texture_array_layers),
            max_texture_dimension_1d: Some(limits.max_texture_dimension_1d),
            max_texture_dimension_2d: Some(limits.max_texture_dimension_2d),
            max_texture_dimension_3d: Some(limits.max_texture_dimension_3d),
            compressed_formats,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_dimensions_leave_the_byte_cap() {
        let limits = Limits {
            max_texture_bytes: 5,
            max_transient_bytes: 6,
            max_texture_array_layers: Some(1),
            max_texture_dimension_1d: Some(2),
            max_texture_dimension_2d: Some(3),
            max_texture_dimension_3d: Some(4),
            compressed_formats: CompressionSupport::BC,
        };
        let unlimited = limits.with_unlimited_dimensions();
        assert_eq!((unlimited.max_texture_array_layers, unlimited.max_texture_dimension_1d), (None, None));
        assert_eq!((unlimited.max_texture_dimension_2d, unlimited.max_texture_dimension_3d), (None, None));
        assert_eq!((unlimited.max_texture_bytes, unlimited.max_transient_bytes), (5, 6));
        assert_eq!(unlimited.compressed_formats.bits(), CompressionSupport::BC.bits());
    }
}
