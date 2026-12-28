use crate::error::{InvalidRequestReason, TextureLoadError};

/// What fills one channel of a texture: a channel of an image, given by its place in the load counted from 0, or a
/// constant.
///
/// Every image reads as RGBA, whatever its file holds. Grey is the same in R, G and B, a missing colour is 0, and a
/// missing alpha is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexMap {
    /// This image's red, or its grey.
    R(u8),

    /// This image's green, or its grey.
    G(u8),

    /// This image's blue, or its grey.
    B(u8),

    /// This image's alpha.
    A(u8),

    /// 1 in every pixel.
    One,

    /// 0 in every pixel.
    Zero,
}

impl TexMap {
    const fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
        let v = match self {
            TexMap::R(v) => v,
            TexMap::G(v) => v,
            TexMap::B(v) => v,
            TexMap::A(v) => v,
            TexMap::One | TexMap::Zero => return Ok(()),
        };

        if v as usize >= image_count {
            return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::MissingImage {
                index: v,
                count: image_count,
            }));
        }

        Ok(())
    }
}

// // 1 Channel Map // //

/// What fills a texture with one channel. Made from an image's number, it takes that image's red.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapR {
    /// What fills red.
    pub r: TexMap,
}

impl TexMapR {
    /// The first image's red, or its grey.
    pub const R: Self = Self { r: TexMap::R(0) };

    pub(crate) fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
        self.r.validate(image_count)?;
        Ok(())
    }
}

impl From<[TexMap; 1]> for TexMapR {
    fn from(value: [TexMap; 1]) -> Self {
        let [r] = value;
        Self { r }
    }
}

impl From<[u8; 1]> for TexMapR {
    fn from(value: [u8; 1]) -> Self {
        let [r] = value;
        Self { r: TexMap::R(r) }
    }
}

// // 2 Channel Map // //

/// What fills a texture with two channels. Made from two images' numbers, it takes the first's red and the second's
/// green.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapRg {
    /// What fills red.
    pub r: TexMap,

    /// What fills green.
    pub g: TexMap,
}

impl TexMapRg {
    /// The first image's red and green.
    pub const RG: Self = Self { r: TexMap::R(0), g: TexMap::G(0) };

    pub(crate) fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
        self.r.validate(image_count)?;
        self.g.validate(image_count)?;
        Ok(())
    }
}

impl From<[TexMap; 2]> for TexMapRg {
    fn from(value: [TexMap; 2]) -> Self {
        let [r, g] = value;
        Self { r, g }
    }
}

impl From<[u8; 2]> for TexMapRg {
    fn from(value: [u8; 2]) -> Self {
        let [r, g] = value;
        Self { r: TexMap::R(r), g: TexMap::G(g) }
    }
}

// // 4 Channel Map // //

/// What fills a texture with four channels. Made from three images' numbers, it takes the first's red, the second's
/// green and the third's blue, with an alpha of 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapRgba {
    /// What fills red.
    pub r: TexMap,

    /// What fills green.
    pub g: TexMap,

    /// What fills blue.
    pub b: TexMap,

    /// What fills alpha.
    pub a: TexMap,
}

impl TexMapRgba {
    /// The first image's colour, with an alpha of 1 whatever it holds.
    pub const RGB: Self = Self { r: TexMap::R(0), g: TexMap::G(0), b: TexMap::B(0), a: TexMap::One };

    /// The first image as it is, alpha included.
    pub const RGBA: Self = Self { r: TexMap::R(0), g: TexMap::G(0), b: TexMap::B(0), a: TexMap::A(0) };

    /// Replaces the alpha mapping. A greyscale mask is read through its red channel, as in
    /// `TexMapRgba::RGB.with_alpha(TexMap::R(1))`, since an image without alpha reads as opaque.
    #[must_use]
    pub const fn with_alpha(self, a: TexMap) -> Self {
        Self { a, ..self }
    }

    pub(crate) fn validate(self, image_count: usize) -> Result<(), TextureLoadError> {
        self.r.validate(image_count)?;
        self.g.validate(image_count)?;
        self.b.validate(image_count)?;
        self.a.validate(image_count)?;
        Ok(())
    }
}

impl From<[TexMap; 3]> for TexMapRgba {
    fn from(value: [TexMap; 3]) -> Self {
        let [r, g, b] = value;
        Self { r, g, b, a: TexMap::One }
    }
}

// There is no four-integer version: the fourth would have to mean an image's alpha, which is 1 for
// a grey mask, so the mask would be silently lost. `TexMapRgba::with_alpha` names the channel.
impl From<[u8; 3]> for TexMapRgba {
    fn from(value: [u8; 3]) -> Self {
        let [r, g, b] = value;
        Self { r: TexMap::R(r), g: TexMap::G(g), b: TexMap::B(b), a: TexMap::One }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_channel_has_to_name_an_image_the_load_has() {
        // With two images, the third is missing from whichever channel names it.
        assert!(TexMapR::from([1]).validate(2).is_ok());
        assert!(TexMapR::from([2]).validate(2).is_err());

        assert!(TexMapRg::from([0, 1]).validate(2).is_ok());
        for mapping in [[2, 0], [0, 2]] {
            assert!(TexMapRg::from(mapping).validate(2).is_err(), "{mapping:?}");
        }

        assert!(TexMapRgba::from([0, 1, 1]).with_alpha(TexMap::A(1)).validate(2).is_ok());
        assert!(TexMapRgba::from([0, 1, 1]).with_alpha(TexMap::A(2)).validate(2).is_err());
        for mapping in [[2, 0, 0], [0, 2, 0], [0, 0, 2]] {
            assert!(TexMapRgba::from(mapping).validate(2).is_err(), "{mapping:?}");
        }
    }

    #[test]
    fn constants_need_no_image() {
        assert!(TexMapRg::from([TexMap::One, TexMap::Zero]).validate(0).is_ok());
    }
}
