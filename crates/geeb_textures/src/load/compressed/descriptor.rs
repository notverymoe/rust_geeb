use crate::{
    error::{InvalidRequestReason, TextureLoadError},
    limits::Limits,
    load::{AlphaMode, ImageSource},
    probe::TransferFunction,
};

use super::{CompressedFormat, CompressedTarget};

/// What a [`load_compressed`](crate::load_compressed) or a [`load_streamed`](crate::load_streamed) is asked for.
pub struct CompressedLoadDescriptor<'a> {
    pub(crate) limits: Limits,
    pub(crate) target: CompressedTarget,
    pub(crate) format: CompressedFormat,
    pub(crate) alpha_mode: Option<AlphaMode>,
    pub(crate) transfer_function: Option<TransferFunction>,
    pub(crate) max_side: Option<u32>,
    pub(crate) source: ImageSource<'a>,
}

impl<'a> CompressedLoadDescriptor<'a> {
    /// Asks for a texture made from one file. The format says what the texture is for, and the limits say which
    /// compressed formats it can be.
    #[must_use]
    pub const fn new(
        limits: Limits,
        target: CompressedTarget,
        format: CompressedFormat,
        source: ImageSource<'a>,
    ) -> Self {
        Self {
            limits,
            target,
            format,
            alpha_mode: Some(AlphaMode::Straight),
            transfer_function: None,
            max_side: None,
            source,
        }
    }
}

impl CompressedLoadDescriptor<'_> {
    /// Sets the alpha mode the texture has to have, or `None` to take either.
    ///
    /// A load only takes straight alpha unless this is set, and never converts. A file is premultiplied if its tool
    /// marked it so. [`TextureLoad::alpha_mode`](crate::TextureLoad::alpha_mode) says which the texture has.
    #[must_use]
    pub const fn with_alpha_mode(self, alpha_mode: Option<AlphaMode>) -> Self {
        Self { alpha_mode, ..self }
    }

    /// Sets the transfer function the file's colour has to have, or `None` to take any, which is the default.
    ///
    /// A load never converts, so this only rejects a file that says it has another. It doesn't choose between
    /// [`Rgba`](CompressedFormat::Rgba) and [`RgbaSrgb`](CompressedFormat::RgbaSrgb), and neither does the file. The
    /// texture reports it either way, in [`TextureLoad::transfer_function`](crate::TextureLoad::transfer_function).
    #[must_use]
    pub const fn with_transfer_function(self, transfer_function: Option<TransferFunction>) -> Self {
        Self { transfer_function, ..self }
    }

    /// Sets the most pixels a side the texture can have, or `None` for the file's own size, which is the default. It's
    /// for a quality setting, or a device whose limit is lower than the files are large.
    ///
    /// The texture's largest mip level is then the largest of the file's that fits, and the ones above it are left out.
    /// [`load_streamed`](crate::load_streamed) doesn't read those at all. A cart that wants some textures sharper than
    /// others gives them a higher one.
    ///
    /// It's never an error: where no level fits, such as in a file without mip levels, the texture is the smallest one
    /// that can be a texture of its own, which takes a width and height that are multiples of 4. That still has to be
    /// within the load's [`Limits`]. A fallback doesn't follow it, since images rarely hold any other size.
    #[must_use]
    pub const fn with_max_side(self, max_side: Option<u32>) -> Self {
        Self { max_side, ..self }
    }
}

impl CompressedLoadDescriptor<'_> {
    /// Returns the same request for another file.
    pub(crate) const fn with_source(self, source: ImageSource<'_>) -> CompressedLoadDescriptor<'_> {
        let Self { limits, target, format, alpha_mode, transfer_function, max_side, source: _ } = self;
        CompressedLoadDescriptor { limits, target, format, alpha_mode, transfer_function, max_side, source }
    }

    /// Returns the request, having checked what can be before anything is read.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRequestReason::NoFiles`] if the file is given by path and the load has no files.
    pub(crate) fn validate(self, has_files: bool) -> Result<Self, TextureLoadError> {
        // Check no file sources when no VFS
        if !has_files {
            if let ImageSource::Path(path) = self.source {
                let reason = InvalidRequestReason::NoFiles(path.to_relative_path_buf());
                return Err(TextureLoadError::InvalidRequest(reason));
            }
        }

        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use geeb_core_files::path::Path;

    use super::*;
    use crate::limits::CompressionSupport;

    const LIMITS: Limits = Limits {
        max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
        max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
        max_texture_array_layers: None,
        max_texture_dimension_1d: None,
        max_texture_dimension_2d: None,
        max_texture_dimension_3d: None,
        compressed_formats: CompressionSupport::all(),
    };

    fn descriptor(source: ImageSource<'_>) -> CompressedLoadDescriptor<'_> {
        CompressedLoadDescriptor::new(LIMITS, CompressedTarget::Cubemap, CompressedFormat::Rg, source)
    }

    #[test]
    fn a_load_has_defaults_until_its_told_otherwise() {
        let descriptor = || descriptor(ImageSource::Bytes(b""));
        assert_eq!((descriptor().target, descriptor().format), (CompressedTarget::Cubemap, CompressedFormat::Rg));
        assert_eq!(descriptor().alpha_mode, Some(AlphaMode::Straight));
        for alpha_mode in [None, Some(AlphaMode::Premultiplied)] {
            assert_eq!(descriptor().with_alpha_mode(alpha_mode).alpha_mode, alpha_mode);
        }
        assert_eq!((descriptor().transfer_function, descriptor().max_side), (None, None));
        assert_eq!(descriptor().with_max_side(Some(1024)).max_side, Some(1024));
        let srgb = Some(TransferFunction::Srgb);
        assert_eq!(descriptor().with_transfer_function(srgb).transfer_function, srgb);
    }

    #[test]
    fn only_a_path_needs_files() {
        assert!(descriptor(ImageSource::Bytes(b"")).validate(false).is_ok());
        let path = Path::new("/data/door.ktx2");
        assert!(descriptor(ImageSource::Path(path)).validate(true).is_ok());
        let error = descriptor(ImageSource::Path(path)).validate(false).err().expect("there are no files");
        assert!(
            matches!(&error, TextureLoadError::InvalidRequest(InvalidRequestReason::NoFiles(found)) if found == path),
            "{error}"
        );
    }
}
