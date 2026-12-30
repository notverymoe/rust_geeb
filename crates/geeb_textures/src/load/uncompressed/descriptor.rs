use crate::{
    error::{InvalidRequestReason, TextureLoadError},
    limits::Limits,
    load::{AlphaMode, ImageSource, ImageSources},
    probe::TransferFunction,
};

use super::{Format, Target};

/// What a [`load`](crate::load) is asked for.
pub struct TextureLoadDescriptor<'a> {
    pub(crate) limits: Limits,
    pub(crate) target: Target,
    pub(crate) format: Format,
    pub(crate) alpha_mode: Option<AlphaMode>,
    pub(crate) transfer_function: Option<TransferFunction>,
    pub(crate) browser_decoding: bool,
    pub(crate) sources: ImageSources<'a>,
}

impl<'a> TextureLoadDescriptor<'a> {
    /// Asks for a texture made from one to four images, which the format's channel mapping counts from 0. Any other
    /// number doesn't compile.
    ///
    /// Images packed together have to be the same size once they're upright.
    #[must_use]
    pub const fn new<const N: usize>(
        limits: Limits,
        target: Target,
        format: Format,
        images: [ImageSource<'a>; N],
    ) -> Self {
        Self {
            limits,
            target,
            format,
            alpha_mode: Some(AlphaMode::Straight),
            transfer_function: None,
            browser_decoding: true,
            sources: ImageSources::new(images),
        }
    }

    /// The same as [`new`](Self::new), for a number of images that's only known at runtime.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRequestReason::ImageCount`] if there are none, or more than four.
    pub const fn try_new(
        limits: Limits,
        target: Target,
        format: Format,
        images: &[ImageSource<'a>],
    ) -> Result<Self, TextureLoadError> {
        let Some(sources) = ImageSources::try_new(images) else {
            return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::ImageCount(images.len())));
        };
        Ok(Self {
            limits,
            target,
            format,
            alpha_mode: Some(AlphaMode::Straight),
            transfer_function: None,
            browser_decoding: true,
            sources,
        })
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

    /// Sets the transfer function the images' colour has to have, or `None` to take any, which is the default.
    ///
    /// A load never converts, so this only rejects images that say they have another. One that doesn't say is taken at
    /// the cart's word, which goes for every JPEG and WebP, and for any file that only has an ICC profile. The texture
    /// data reports it either way, in [`TextureLoad::transfer_function`](crate::TextureLoad::transfer_function).
    #[must_use]
    pub const fn with_transfer_function(self, transfer_function: Option<TransferFunction>) -> Self {
        Self { transfer_function, ..self }
    }

    /// Sets whether web builds decode images in the browser where they can, which is the default. It changes nothing
    /// natively.
    ///
    /// The browser decodes away from the page's thread, so frames keep coming. It's given opaque, upright PNG, JPEG,
    /// WebP and JPEG XL of up to 8 bits per channel, and whatever it can't decode goes to GEEB's own decoders. Those
    /// take over completely with this off, to compare the two, or where exact values matter: lossy JPEG and WebP come
    /// out a little different in some browsers, by up to about 10 in 255.
    #[must_use]
    pub const fn with_browser_decoding(self, browser_decoding: bool) -> Self {
        Self { browser_decoding, ..self }
    }
}

impl TextureLoadDescriptor<'_> {
    /// Returns the same request for other images.
    #[cfg(feature = "basisu")]
    pub(crate) const fn with_sources(self, sources: ImageSources<'_>) -> TextureLoadDescriptor<'_> {
        let Self { limits, target, format, alpha_mode, transfer_function, browser_decoding, sources: _ } = self;
        TextureLoadDescriptor { limits, target, format, alpha_mode, transfer_function, browser_decoding, sources }
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{limits::CompressionSupport, load::TexMapRgba};

    #[test]
    fn a_load_has_defaults_until_its_told_otherwise() {
        let limits = Limits {
            max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
            max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
            max_texture_array_layers: None,
            max_texture_dimension_1d: None,
            max_texture_dimension_2d: None,
            max_texture_dimension_3d: None,
            compressed_formats: CompressionSupport::empty(),
        };
        let descriptor = || {
            let format = Format::Rgba8Unorm(TexMapRgba::RGBA);
            TextureLoadDescriptor::new(limits, Target::D2, format, [ImageSource::Bytes(b"")])
        };
        assert_eq!(descriptor().alpha_mode, Some(AlphaMode::Straight));
        for alpha_mode in [None, Some(AlphaMode::Premultiplied)] {
            assert_eq!(descriptor().with_alpha_mode(alpha_mode).alpha_mode, alpha_mode);
        }
        assert!(descriptor().browser_decoding);
        assert!(!descriptor().with_browser_decoding(false).browser_decoding);
        assert_eq!(descriptor().transfer_function, None);
        let srgb = Some(TransferFunction::Srgb);
        assert_eq!(descriptor().with_transfer_function(srgb).transfer_function, srgb);
    }
}
