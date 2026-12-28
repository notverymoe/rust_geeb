//! How an image's values stand for light.

use std::fmt;

/// How stored colour values stand for light. Alpha is always linear.
///
/// This is what a file says about itself, which tools often write without being asked, data textures included. A load
/// never converts between them, and an sRGB texture format decodes its values as sRGB whatever the file says.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum TransferFunction {
    /// The sRGB curve, which nearly all 8-bit colour uses.
    Srgb,

    /// Values are proportional to light, as in most HDR images and in data.
    Linear,

    /// Light is the value to this power, such as 2.2.
    Gamma(f32),

    /// The curve of HD video, BT.709.
    Bt709,

    /// HDR video's absolute curve, where 1 is 10,000 nits.
    Pq,

    /// HDR broadcast's relative curve, hybrid log-gamma.
    Hlg,
}

#[cfg_attr(
    not(any(feature = "png", feature = "jxl", feature = "ktx2")),
    allow(dead_code, reason = "only some formats give a gamma")
)]
impl TransferFunction {
    /// Returns the function for the power that turned light into values, such as 0.45455, or `None` if it isn't one.
    pub(crate) fn from_encoding_gamma(power: f32) -> Option<Self> {
        // Rounded to thousandths, so that files which mean the same thing are equal however they wrote it. Anything
        // that isn't a power ends up as 0 or the largest number.
        match (1000.0 / power).round() as u32 {
            0 | u32::MAX => None,
            1000 => Some(Self::Linear),
            thousandths => Some(Self::Gamma(thousandths as f32 / 1000.0)),
        }
    }
}

impl fmt::Display for TransferFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Srgb => f.write_str("sRGB"),
            Self::Linear => f.write_str("linear"),
            Self::Gamma(gamma) => write!(f, "gamma {gamma}"),
            Self::Bt709 => f.write_str("BT.709"),
            Self::Pq => f.write_str("PQ"),
            Self::Hlg => f.write_str("HLG"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gammas_are_rounded_so_they_can_be_compared() {
        for power in [0.45455, 0.454_55, 1.0 / 2.2] {
            assert_eq!(TransferFunction::from_encoding_gamma(power), Some(TransferFunction::Gamma(2.2)));
        }
        assert_eq!(TransferFunction::from_encoding_gamma(1.0), Some(TransferFunction::Linear));
        for power in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(TransferFunction::from_encoding_gamma(power), None, "{power}");
        }
    }

    #[test]
    fn each_has_a_name_for_errors() {
        assert_eq!(TransferFunction::Gamma(2.2).to_string(), "gamma 2.2");
        assert_eq!(TransferFunction::Srgb.to_string(), "sRGB");
    }
}
