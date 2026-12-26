use super::{Channels, TexMap, TexMapR, TexMapRg, TexMapRgba, TextureLoadError};

/// The format of the texture to make, with the channel of an image that fills each of its channels.
///
/// Values are stored as the file has them, whatever it says about its colour. An image with more than 8 bits per
/// channel needs one of the floats, which take any image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// One 8-bit channel, from 0 to 1.
    R8Unorm(TexMapR),
    /// Two 8-bit channels, from 0 to 1.
    Rg8Unorm(TexMapRg),
    /// Four 8-bit channels, from 0 to 1, for data such as normals and masks.
    Rgba8Unorm(TexMapRgba),

    /// Four 8-bit channels, for colour stored as sRGB. Shaders read R, G and B as linear light, and A as it's stored.
    Rgba8UnormSrgb(TexMapRgba),

    /// One 16-bit float.
    R16Float(TexMapR),
    /// Two 16-bit floats.
    Rg16Float(TexMapRg),
    /// Four 16-bit floats, the usual choice for HDR colour.
    Rgba16Float(TexMapRgba),

    /// One 32-bit float.
    R32Float(TexMapR),
    /// Two 32-bit floats.
    Rg32Float(TexMapRg),
    /// Four 32-bit floats.
    Rgba32Float(TexMapRgba),
}

impl Format {
    /// Returns how many bytes a channel is.
    pub(crate) const fn sample_bytes(self) -> u32 {
        match self {
            Format::R8Unorm(_) | Format::Rg8Unorm(_) | Format::Rgba8Unorm(_) | Format::Rgba8UnormSrgb(_) => 1,
            Format::R16Float(_) | Format::Rg16Float(_) | Format::Rgba16Float(_) => 2,
            Format::R32Float(_) | Format::Rg32Float(_) | Format::Rgba32Float(_) => 4,
        }
    }

    /// Returns how many bytes a pixel is.
    pub(crate) const fn pixel_bytes(self) -> u32 {
        let channels = match self {
            Format::R8Unorm(_) | Format::R16Float(_) | Format::R32Float(_) => 1,
            Format::Rg8Unorm(_) | Format::Rg16Float(_) | Format::Rg32Float(_) => 2,
            Format::Rgba8Unorm(_) | Format::Rgba8UnormSrgb(_) | Format::Rgba16Float(_) | Format::Rgba32Float(_) => 4,
        };
        channels * self.sample_bytes()
    }

    /// Returns the format of the texture in wgpu.
    pub(crate) const fn wgpu_format(self) -> wgpu::TextureFormat {
        match self {
            Format::R8Unorm(_) => wgpu::TextureFormat::R8Unorm,
            Format::Rg8Unorm(_) => wgpu::TextureFormat::Rg8Unorm,
            Format::Rgba8Unorm(_) => wgpu::TextureFormat::Rgba8Unorm,
            Format::Rgba8UnormSrgb(_) => wgpu::TextureFormat::Rgba8UnormSrgb,
            Format::R16Float(_) => wgpu::TextureFormat::R16Float,
            Format::Rg16Float(_) => wgpu::TextureFormat::Rg16Float,
            Format::Rgba16Float(_) => wgpu::TextureFormat::Rgba16Float,
            Format::R32Float(_) => wgpu::TextureFormat::R32Float,
            Format::Rg32Float(_) => wgpu::TextureFormat::Rg32Float,
            Format::Rgba32Float(_) => wgpu::TextureFormat::Rgba32Float,
        }
    }

    /// Returns what a shader samples from each channel of the texture, which for one the format doesn't have is 0,
    /// or 1 for alpha.
    ///
    /// This is about the texture, not its images: a grey image still reads as grey in R, G and B.
    pub(crate) const fn mapping(self) -> TexMapRgba {
        match self {
            Format::R8Unorm(v) | Format::R16Float(v) | Format::R32Float(v) => {
                TexMapRgba { r: v.r, g: TexMap::Zero, b: TexMap::Zero, a: TexMap::One }
            }
            Format::Rg8Unorm(v) | Format::Rg16Float(v) | Format::Rg32Float(v) => {
                TexMapRgba { r: v.r, g: v.g, b: TexMap::Zero, a: TexMap::One }
            }
            Format::Rgba8Unorm(v) | Format::Rgba8UnormSrgb(v) | Format::Rgba16Float(v) | Format::Rgba32Float(v) => v,
        }
    }

    pub(crate) fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
        match self {
            Format::R8Unorm(v) => v.validate(image_count),
            Format::Rg8Unorm(v) => v.validate(image_count),
            Format::Rgba8Unorm(v) => v.validate(image_count),
            Format::Rgba8UnormSrgb(v) => v.validate(image_count),
            Format::R16Float(v) => v.validate(image_count),
            Format::Rg16Float(v) => v.validate(image_count),
            Format::Rgba16Float(v) => v.validate(image_count),
            Format::R32Float(v) => v.validate(image_count),
            Format::Rg32Float(v) => v.validate(image_count),
            Format::Rgba32Float(v) => v.validate(image_count),
        }
    }

    pub(crate) const fn channels(self) -> Channels {
        match self {
            Format::R8Unorm(_) | Format::R16Float(_) | Format::R32Float(_) => Channels::Grey,
            Format::Rg8Unorm(_) | Format::Rg16Float(_) | Format::Rg32Float(_) => Channels::Rg,
            Format::Rgba8Unorm(_) | Format::Rgba8UnormSrgb(_) | Format::Rgba16Float(_) | Format::Rgba32Float(_) => {
                Channels::Rgba
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wgpus_format_has_the_same_pixels() {
        let (r, rg, rgba) = (TexMapR::R, TexMapRg::RG, TexMapRgba::RGBA);
        for format in [
            Format::R8Unorm(r),
            Format::Rg8Unorm(rg),
            Format::Rgba8Unorm(rgba),
            Format::Rgba8UnormSrgb(rgba),
            Format::R16Float(r),
            Format::Rg16Float(rg),
            Format::Rgba16Float(rgba),
            Format::R32Float(r),
            Format::Rg32Float(rg),
            Format::Rgba32Float(rgba),
        ] {
            let wgpu_format = format.wgpu_format();
            assert_eq!(wgpu_format.block_copy_size(None), Some(format.pixel_bytes()), "{format:?}");
            assert_eq!(u32::from(wgpu_format.components()), format.channels().count(), "{format:?}");
            let is_srgb = wgpu_format.remove_srgb_suffix() != wgpu_format;
            assert_eq!(is_srgb, matches!(format, Format::Rgba8UnormSrgb(_)), "{format:?}");
        }
    }
}

// TODO currently exists as design reference
// #[derive(Debug, Clone, Copy)]
// pub(crate) enum FormatCompressed {
//     R,

//     Rg,

//     Rgb,
//     RgbSrgb,

//     Rgba,
//     RgbaSrgb,
// }
