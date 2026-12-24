use super::{TexMap, TexMapR, TexMapRg, TexMapRgba, TextureLoadError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    R8Unorm(TexMapR),
    Rg8Unorm(TexMapRg),
    Rgba8Unorm(TexMapRgba),

    Rgba8UnormSrgb(TexMapRgba),

    R16Float(TexMapR),
    Rg16Float(TexMapRg),
    Rgba16Float(TexMapRgba),

    R32Float(TexMapR),
    Rg32Float(TexMapRg),
    Rgba32Float(TexMapRgba),
}

impl Format {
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

    pub(super) fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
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
