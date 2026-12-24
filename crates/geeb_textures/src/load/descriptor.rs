use super::{AlphaMode, Format, ImageSource, ImageSources, InvalidRequestReason, Target, TextureLoadError};
use crate::limits::Limits;

pub struct TextureLoadDescriptor<'a> {
    pub(crate) limits: Limits,
    pub(crate) target: Target,
    pub(crate) format: Format,
    pub(crate) alpha_mode: Option<AlphaMode>,
    pub(crate) sources: ImageSources<'a>,
}

impl<'a> TextureLoadDescriptor<'a> {
    #[must_use]
    pub const fn new<const N: usize>(
        limits: Limits,
        target: Target,
        format: Format,
        images: [ImageSource<'a>; N],
    ) -> Self {
        Self { limits, target, format, alpha_mode: Some(AlphaMode::Straight), sources: ImageSources::new(images) }
    }

    #[must_use]
    pub const fn try_new(limits: Limits, target: Target, format: Format, images: &[ImageSource<'a>]) -> Self {
        Self { limits, target, format, alpha_mode: Some(AlphaMode::Straight), sources: ImageSources::try_new(images) }
    }
}

impl TextureLoadDescriptor<'_> {
    /// Sets the alpha mode the texture has to have, or `None` to take either.
    ///
    /// A load only takes straight alpha unless this is set, and never converts. `OpenEXR` files are premultiplied by
    /// convention, so one with an alpha channel needs this even if it's opaque, which its header can't tell.
    /// [`TextureLoad::alpha_mode`](crate::TextureLoad::alpha_mode) says which the texture has.
    #[must_use]
    pub const fn with_alpha_mode(self, alpha_mode: Option<AlphaMode>) -> Self {
        Self { alpha_mode, ..self }
    }
}

impl TextureLoadDescriptor<'_> {
    pub(crate) fn validate(self, has_files: bool) -> Result<Self, TextureLoadError> {
        self.format.validate(self.sources.as_slice().len())?;

        // Check no file sources when no VFS
        if !has_files {
            for source in &self.sources {
                if let ImageSource::Path(path) = source {
                    let reason = InvalidRequestReason::NoFiles(path.to_relative_path_buf());
                    return Err(TextureLoadError::InvalidRequest(reason));
                }
            }
        }

        Ok(self)
    }
}
