use super::{InvalidRequestReason, TextureLoadError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexMap {
    R(u8),
    G(u8),
    B(u8),
    A(u8),
    One,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapR {
    pub r: TexMap,
}

impl TexMapR {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapRg {
    pub r: TexMap,
    pub g: TexMap,
}

impl TexMapRg {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexMapRgba {
    pub r: TexMap,
    pub g: TexMap,
    pub b: TexMap,
    pub a: TexMap,
}

impl TexMapRgba {
    pub const RGB: Self = Self { r: TexMap::R(0), g: TexMap::G(0), b: TexMap::B(0), a: TexMap::One };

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
