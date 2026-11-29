//! The present target: the format the present renders into, and who applies
//! the sRGB encoding (D6, D7).
//!
//! Surface configuration produces it, each [`Frame`](crate::Frame) carries
//! it, and the present's pipeline is built for it.

/// Who applies the sRGB encoding when the framebuffer is presented.
///
/// Matched exhaustively in [`shader_constant`](Self::shader_constant), so a
/// new encoding (milestone 4's HDR ones) fails to compile until it has a
/// number for the present shader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PresentEncoding {
    /// The surface's format is `*Srgb`, so the hardware encodes on write and
    /// the shader writes linear light.
    HardwareSrgb,

    /// The surface's format is plain unorm, so the shader encodes, with the
    /// exact inverse of the hardware's sRGB decode. Used on web, where
    /// canvases offer no sRGB formats.
    SoftwareSrgb,
}

impl PresentEncoding {

    /// Returns the value of the present shader's `TARGET_ENCODING` override
    /// for this encoding.
    ///
    /// Each value must match the shader's `TARGET_ENCODING_*` constant for
    /// the same encoding; `encoding_constants_match_the_pipeline` checks
    /// that against `present.wgsl`.
    #[must_use]
    pub(super) const fn shader_constant(self) -> u32 {
        match self {
            Self::HardwareSrgb => 0,
            Self::SoftwareSrgb => 1,
        }
    }

}

/// How the present writes to the current surface: the format it renders
/// into, and who encodes (D7).
///
/// Only surface configuration creates one, and each [`Frame`](crate::Frame)
/// carries the one its surface was configured with. The
/// [`Presenter`](crate::Presenter) rebuilds its pipeline whenever the target
/// changes. Carts never see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PresentTarget {
    /// The format of the view the present renders into, which is also the
    /// pipeline's colour target format.
    pub(crate) format: wgpu::TextureFormat,

    /// Who applies the sRGB encoding.
    pub(crate) encoding: PresentEncoding,
}
