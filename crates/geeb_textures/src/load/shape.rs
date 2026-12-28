use crate::{
    error::{ImageError, TextureLoadError, UnsupportedReason},
    limits::Limits,
    probe::{Encoding, ImageHeaderInfo, PixelEncoding},
};

use super::{Format, ImageSources, Target};

/// The size of the texture a load makes, known before anything is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TextureShape {
    /// The width, height, and depth or layers of the largest mip level.
    pub size: [u32; 3],

    /// The width and height of the part of an upright image that each layer takes. It's the whole image if it isn't
    /// cut up, which `grid` can't tell, since a 2D sheet has one and stays whole.
    pub tile: [u32; 2],

    /// The columns and rows of tiles in each image, or `[1, 1]` if it isn't a sheet.
    pub grid: [u32; 2],

    /// How many mip levels there are.
    pub mip_levels: u32,

    /// Whether the third side halves with each level, as a 3D texture's depth does, or stays the same, as layers do.
    pub mips_halve_depth: bool,
}

impl TextureShape {
    /// Returns the shape of the texture images with these headers make together, having checked that they can.
    ///
    /// # Errors
    ///
    /// Returns the first image that doesn't fit the format, the target, the limits, or the images before it.
    pub(crate) fn resolve(
        limits: &Limits,
        target: Target,
        format: Format,
        headers: &[ImageHeaderInfo],
        sources: &ImageSources<'_>,
    ) -> Result<Self, TextureLoadError> {
        let mut first: Option<Self> = None;
        for (index, header) in headers.iter().enumerate() {
            let shape = Self::of_image(limits, target, format, header).and_then(|shape| {
                if let Some(first) = first {
                    check_same_size(header, &headers[0])?;
                    shape.check_same_mips(first)?;
                }
                Ok(shape)
            });
            let shape = shape.map_err(|reason| ImageError::Unsupported(reason).at(sources.id(index)))?;
            if shape.mip_levels < header.mip_levels {
                log::warn!("Discarded the embedded mipmaps of {}: {target} can't use them", sources.id(index));
            }
            first = first.or(Some(shape));
        }
        Ok(first.expect("a load has at least one image"))
    }

    /// Returns the shape of the texture one image makes.
    fn of_image(
        limits: &Limits,
        target: Target,
        format: Format,
        header: &ImageHeaderInfo,
    ) -> Result<Self, UnsupportedReason> {
        if let Encoding::Pixels(PixelEncoding { bits_per_channel, .. }) = header.encoding
            && bits_per_channel > 8
            && format.sample_bytes() == 1
        {
            return Err(UnsupportedReason::TooPrecise { bits_per_channel });
        }

        let shape = target.texture_shape(limits, header)?;
        let bytes = shape.bytes(format);
        if bytes > limits.max_texture_bytes {
            return Err(UnsupportedReason::TooManyBytes { bytes, limit: limits.max_texture_bytes });
        }
        // The image can be far larger than what's taken of it.
        if header.transient_bytes > limits.max_transient_bytes {
            return Err(UnsupportedReason::TooManyTransientBytes {
                bytes: header.transient_bytes,
                limit: limits.max_transient_bytes,
            });
        }
        Ok(shape)
    }

    /// Checks that an image gives as many mip levels as a pack's first.
    const fn check_same_mips(self, first: Self) -> Result<(), UnsupportedReason> {
        if self.mip_levels != first.mip_levels {
            return Err(UnsupportedReason::DifferentMips { levels: self.mip_levels, first: first.mip_levels });
        }
        Ok(())
    }

    /// Returns a mip level's width, height, and depth or layers.
    pub(crate) fn level_size(self, level: u32) -> [u32; 3] {
        let halve = |side: u32| (side >> level).max(1);
        let [width, height, depth] = self.size;
        [halve(width), halve(height), if self.mips_halve_depth { halve(depth) } else { depth }]
    }

    /// Returns how many bytes every level takes together in `format`, or the most a `u64` holds if it's more.
    pub(crate) fn bytes(self, format: Format) -> u64 {
        (0..self.mip_levels).map(|level| self.level_bytes(level, format)).fold(0, u64::saturating_add)
    }

    /// Returns how many bytes a mip level takes in `format`, or the most a `u64` holds if it's more.
    pub(crate) fn level_bytes(self, level: u32, format: Format) -> u64 {
        let pixels = self.level_size(level).into_iter().map(u64::from).fold(1, u64::saturating_mul);
        pixels.saturating_mul(format.pixel_bytes().into())
    }
}

/// Checks that an image is the size of a pack's first once both are upright, so that the same target cuts them the
/// same way.
fn check_same_size(image: &ImageHeaderInfo, first: &ImageHeaderInfo) -> Result<(), UnsupportedReason> {
    let size = |header: &ImageHeaderInfo| {
        let [width, height] = header.upright_size();
        [width, height, header.depth]
    };
    if size(image) != size(first) {
        return Err(UnsupportedReason::DifferentSize { size: size(image), first: size(first) });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{ImageSource, TexMapR, TexMapRgba, Tiling};
    use crate::{
        limits::CompressionSupport,
        probe::{ChannelOrder, Orientation, SampleType, testing::IMAGE},
    };

    const LIMITS: Limits = Limits {
        max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
        max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
        max_texture_array_layers: Some(256),
        max_texture_dimension_1d: Some(8192),
        max_texture_dimension_2d: Some(8192),
        max_texture_dimension_3d: Some(2048),
        compressed_formats: CompressionSupport::empty(),
    };

    const RGBA8: Format = Format::Rgba8Unorm(TexMapRgba::RGBA);

    /// A KTX2 array's or 3D texture's layers, taken as they are.
    const ARRAY: Target = Target::D2Array(Tiling::NONE);
    const VOLUME: Target = Target::D3(Tiling::NONE);

    /// Returns an image of this width, height and depth.
    const fn image([width, height, depth]: [u32; 3]) -> ImageHeaderInfo {
        ImageHeaderInfo { width, height, depth, ..IMAGE }
    }

    /// Resolves the texture's shape, or gives which image was wrong and why.
    fn resolve(
        limits: &Limits,
        target: Target,
        format: Format,
        headers: &[ImageHeaderInfo],
    ) -> Result<TextureShape, (usize, UnsupportedReason)> {
        let sources = vec![ImageSource::Bytes(&[]); headers.len()];
        let sources = ImageSources::try_new(&sources).expect("a pack has 1 to 4 images");
        TextureShape::resolve(limits, target, format, headers, &sources).map_err(unsupported)
    }

    /// Returns which image an error is about, and why it's unsupported.
    fn unsupported(error: TextureLoadError) -> (usize, UnsupportedReason) {
        match error {
            TextureLoadError::Unsupported { image, reason } => (image.index, reason),
            error => panic!("{error:?}"),
        }
    }

    /// Returns how many of an image's levels a target takes.
    fn levels(target: Target, header: ImageHeaderInfo) -> u32 {
        resolve(&LIMITS, target, RGBA8, &[header]).expect("the image fits").mip_levels
    }

    #[test]
    fn more_than_8_bits_need_a_format_with_more() {
        let encoding = |bits_per_channel, sample_type| {
            Encoding::Pixels(PixelEncoding { bits_per_channel, sample_type, channel_order: ChannelOrder::Rgb })
        };
        let deep = ImageHeaderInfo { encoding: encoding(16, SampleType::Uint), ..IMAGE };
        let error = resolve(&LIMITS, Target::D2, RGBA8, &[IMAGE, deep]);
        assert_eq!(error, Err((1, UnsupportedReason::TooPrecise { bits_per_channel: 16 })));

        assert!(resolve(&LIMITS, Target::D2, Format::Rgba16Float(TexMapRgba::RGBA), &[IMAGE, deep]).is_ok());
        // Fewer than 8 are fine.
        let shallow = ImageHeaderInfo { encoding: encoding(1, SampleType::Uint), ..IMAGE };
        assert!(resolve(&LIMITS, Target::D2, RGBA8, &[shallow]).is_ok());
    }

    #[test]
    fn a_packs_images_have_to_be_the_same_size_once_upright() {
        let error = resolve(&LIMITS, Target::D2, RGBA8, &[image([8, 8, 1]), image([8, 8, 1]), image([8, 4, 1])]);
        assert_eq!(error, Err((2, UnsupportedReason::DifferentSize { size: [8, 4, 1], first: [8, 8, 1] })));

        let tiles = Target::D2Array(Tiling::tiles(24, [1, 1]));
        let sheet = image([3 * 64, 8 * 64, 1]);
        let turned = ImageHeaderInfo { orientation: Orientation::Rotate90, ..image([8 * 64, 3 * 64, 1]) };
        let shape = resolve(&LIMITS, tiles, RGBA8, &[sheet, turned]).expect("they're the same size upright");
        assert_eq!((shape.size, shape.grid), ([64, 64, 24], [3, 8]));

        // The same tiles in another grid would make the same texture, but nothing would say where each one was.
        let error = resolve(&LIMITS, tiles, RGBA8, &[sheet, image([4 * 64, 6 * 64, 1])]);
        assert_eq!(error, Err((1, UnsupportedReason::DifferentSize { size: [256, 384, 1], first: [192, 512, 1] })));
    }

    #[test]
    fn a_pack_needs_the_same_mip_levels() {
        let mipped = ImageHeaderInfo { mip_levels: 3, ..image([8, 8, 1]) };
        assert_eq!(resolve(&LIMITS, Target::D2, RGBA8, &[mipped, mipped]).map(|shape| shape.mip_levels), Ok(3));
        let error = resolve(&LIMITS, Target::D2, RGBA8, &[mipped, image([8, 8, 1])]);
        assert_eq!(error, Err((1, UnsupportedReason::DifferentMips { levels: 1, first: 3 })));
    }

    #[test]
    fn a_files_mips_are_used_where_the_target_has_the_same_structure() {
        let flat = ImageHeaderInfo { mip_levels: 4, ..image([8, 8, 1]) };
        let layered = ImageHeaderInfo { depth: 6, ..flat };
        let volume = ImageHeaderInfo { mips_halve_depth: true, ..layered };

        assert_eq!(levels(Target::D2, flat), 4);
        assert_eq!(levels(ARRAY, flat), 4);
        assert_eq!(levels(ARRAY, layered), 4);
        assert_eq!(levels(Target::D2Array(Tiling::NONE.first(4)), layered), 4);
        assert_eq!(levels(Target::Cubemap, layered), 4);
        assert_eq!(levels(VOLUME, volume), 4);

        // Layers and slices have different numbers of images in their smaller levels.
        assert_eq!(levels(VOLUME, layered), 1);
        assert_eq!(levels(ARRAY, volume), 1);
        assert_eq!(levels(Target::Cubemap, volume), 1);
        assert_eq!(levels(Target::D3(Tiling::NONE.first(4)), volume), 1);
        // A sheet's smaller levels blend its tiles together.
        assert_eq!(levels(Target::D2Array(Tiling::tiles_of_size(4, 4)), flat), 1);
        assert_eq!(levels(Target::Cubemap, ImageHeaderInfo { width: 48, ..flat }), 1);
        // A 1D texture only ever has one.
        assert_eq!(levels(Target::D1, flat), 1);
    }

    #[test]
    fn every_level_counts_towards_the_byte_cap() {
        // 8×8, 4×4, 2×2 and 1×1.
        let mipped = ImageHeaderInfo { mip_levels: 4, ..image([8, 8, 1]) };
        let bytes = 85 * 4;
        assert!(resolve(&LIMITS.with_max_texture_bytes(bytes), Target::D2, RGBA8, &[mipped]).is_ok());
        let error = resolve(&LIMITS.with_max_texture_bytes(bytes - 1), Target::D2, RGBA8, &[mipped]);
        assert_eq!(error, Err((0, UnsupportedReason::TooManyBytes { bytes, limit: bytes - 1 })));

        // It's the texture's format that counts, and layers don't halve but slices do.
        let size =
            |target, format, header| resolve(&LIMITS, target, format, &[header]).map(|shape| shape.bytes(format));
        let layered = ImageHeaderInfo { depth: 6, ..mipped };
        assert_eq!(size(Target::D2, Format::R8Unorm(TexMapR::R), mipped), Ok(85));
        assert_eq!(size(Target::D2, Format::Rgba32Float(TexMapRgba::RGBA), mipped), Ok(85 * 16));
        assert_eq!(size(ARRAY, Format::R8Unorm(TexMapR::R), layered), Ok(85 * 6));
        let volume = ImageHeaderInfo { mips_halve_depth: true, ..layered };
        assert_eq!(size(VOLUME, Format::R8Unorm(TexMapR::R), volume), Ok(64 * 6 + 16 * 3 + 4 + 1));
    }

    #[test]
    fn the_transient_cap_holds_however_little_is_taken() {
        let sheet = ImageHeaderInfo { transient_bytes: 1000, ..image([8192, 8192, 1]) };
        let few = Target::D2Array(Tiling::tiles_of_size(8, 8).first(1));
        assert!(resolve(&LIMITS.with_max_transient_bytes(1000), few, RGBA8, &[sheet]).is_ok());
        let error = resolve(&LIMITS.with_max_transient_bytes(999), few, RGBA8, &[sheet]);
        assert_eq!(error, Err((0, UnsupportedReason::TooManyTransientBytes { bytes: 1000, limit: 999 })));
    }

    #[test]
    fn the_byte_cap_holds_without_the_dimension_limits_and_cannot_overflow() {
        let limits = LIMITS.with_unlimited_dimensions();
        let error = resolve(&limits, ARRAY, RGBA8, &[image([u32::MAX; 3])]);
        let limit = Limits::DEFAULT_MAX_TEXTURE_BYTES;
        assert_eq!(error, Err((0, UnsupportedReason::TooManyBytes { bytes: u64::MAX, limit })));
    }

    #[test]
    fn a_voxel_atlas_keeps_its_mips_and_can_be_over_4_gib() {
        // 65536 tiles of 128, with 4096 inside each layer, down to the level where a tile is one pixel.
        let atlas = ImageHeaderInfo { mip_levels: 8, ..image([8192, 8192, 16]) };
        let limits = LIMITS.with_max_texture_bytes(6 << 30);
        let shape = resolve(&limits, ARRAY, RGBA8, &[atlas]).expect("the cap was raised");
        assert_eq!((shape.size, shape.grid, shape.mip_levels), ([8192, 8192, 16], [1, 1], 8));
        assert!(shape.bytes(RGBA8) > 5 << 30);
        assert!(matches!(resolve(&LIMITS, ARRAY, RGBA8, &[atlas]), Err((0, UnsupportedReason::TooManyBytes { .. }))));
    }
}
