bitflags::bitflags! {
    #[derive(Debug, Clone, Copy)]
    pub struct CompressionSupport: u8 {
        const BC   = 1 << 0;
        const ETC2 = 1 << 1;
        const ASTC = 1 << 2;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_image_decode_bytes: u32,
    pub max_texture_array_layers: Option<u32>,
    pub max_texture_dimension_1d: Option<u32>,
    pub max_texture_dimension_2d: Option<u32>,
    pub max_texture_dimension_3d: Option<u32>,
    pub compressed_formats: CompressionSupport,
}

impl Limits {
    pub const DEFAULT_MAX_IMAGE_DECODE_BYTES: u32 = 1_073_741_824; // 1 GiB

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

    #[must_use]
    pub const fn with_max_image_decode_bytes(self, max_image_decode_bytes: u32) -> Self {
        Self { max_image_decode_bytes, ..self }
    }
}

impl From<&wgpu::Device> for Limits {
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
            max_image_decode_bytes: Self::DEFAULT_MAX_IMAGE_DECODE_BYTES,
            max_texture_array_layers: Some(limits.max_texture_array_layers),
            max_texture_dimension_1d: Some(limits.max_texture_dimension_1d),
            max_texture_dimension_2d: Some(limits.max_texture_dimension_2d),
            max_texture_dimension_3d: Some(limits.max_texture_dimension_3d),
            compressed_formats,
        }
    }
}
