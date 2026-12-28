use basisu::TargetFormat;
use wgpu::TextureFormat;

use crate::{
    error::{InvalidRequestReason, TextureLoadError, UnsupportedReason},
    limits::CompressionSupport,
    load::{ImageSource, TexMap, TexMapRgba},
    probe::{BasisKind, Channels},
};

/// What a compressed texture holds, from which the load picks a format that the device takes.
///
/// Each has one format for devices with BC, which desktops have, and one for those with ETC2 and ASTC, which phones have.
/// [`TextureLoad::format`](crate::TextureLoad::format) says which it was. Shaders read them all as filterable floats,
/// so nothing else has to change with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressedFormat {
    /// One channel of data, such as roughness or height, from the file's red. It's BC4 or EAC R11.
    R,

    /// Two channels of data, such as a normal map's X and Y, from the file's red and alpha. It's BC5 or EAC RG11.
    ///
    /// Basis keeps the second channel in alpha, where it's compressed apart from the first, so the file has to be made
    /// that way: with `-separate_rg_to_color_alpha` in `basisu`, or `--normal_mode` in `toktx`. The second is 1
    /// everywhere if the file has no alpha. Values are from 0 to 1, so a shader has to map a normal's back to -1 to 1.
    Rg,

    /// Data in up to four channels, or HDR colour, read as it's stored. Alpha is 1 if the file has none.
    ///
    /// - **UASTC** is BC7 or ASTC 4x4, and suits channels that have little to do with each other.
    /// - **ETC1S** is BC1 or ETC2 RGB8 if it's opaque, at half the size, and BC3 or ETC2 RGBA8 if not. It stores one
    ///   brightness for red, green and blue together, so it suits colour and not packed data.
    /// - **UASTC HDR** is BC6H, or without BC, `Rgb9e5Ufloat` at four times the size. Only this takes it.
    Rgba,

    /// The same for colour stored as sRGB. Shaders read red, green and blue as linear light, and alpha as it's stored.
    RgbaSrgb,
}

impl CompressedFormat {
    const WGPU_ASTC4X4_UNORM: wgpu::TextureFormat =
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::Unorm };
    const WGPU_ASTC4X4_UNORM_SRGB: wgpu::TextureFormat =
        wgpu::TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel: wgpu::AstcChannel::UnormSrgb };

    /// Returns which of the file's channels fills each of the texture's.
    ///
    /// Two channels are read from the file's red and alpha, which is where Basis keeps them.
    pub(crate) const fn mapping(self) -> TexMapRgba {
        let (r, zero, one) = (TexMap::R(0), TexMap::Zero, TexMap::One);
        match self {
            CompressedFormat::R => TexMapRgba { r, g: zero, b: zero, a: one },
            CompressedFormat::Rg => TexMapRgba { r, g: TexMap::A(0), b: zero, a: one },
            CompressedFormat::Rgba | CompressedFormat::RgbaSrgb => TexMapRgba::RGBA,
        }
    }

    /// Returns the format of the texture in wgpu, and what basisu transcodes to for it.
    ///
    /// `kind` and `channels` are what the probe of `source` found. BC is used where a device has both families.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidRequestReason::NoCompressedFormats`] if the device has neither BC, nor both ETC2 and ASTC, and
    /// [`UnsupportedReason::HdrNotRgba`] if the file is HDR and this isn't [`Rgba`](Self::Rgba).
    pub(crate) fn resolve(
        self,
        support: CompressionSupport,
        encoding: BasisKind,
        channels: Channels,
        source: ImageSource<'_>,
    ) -> Result<(wgpu::TextureFormat, basisu::TargetFormat), TextureLoadError> {
        let has_bc = support.contains(CompressionSupport::BC);
        let has_astc = support.contains(CompressionSupport::ASTC | CompressionSupport::ETC2);

        if !has_bc && !has_astc {
            return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::NoCompressedFormats));
        }

        Ok(match (self, encoding, channels) {
            (CompressedFormat::R, BasisKind::Uastc | BasisKind::Etc1s, _) => {
                if has_bc {
                    (TextureFormat::Bc4RUnorm, TargetFormat::Bc4R)
                } else {
                    (TextureFormat::EacR11Unorm, TargetFormat::EacR11)
                }
            }

            (CompressedFormat::Rg, BasisKind::Uastc | BasisKind::Etc1s, _) => {
                if has_bc {
                    (TextureFormat::Bc5RgUnorm, TargetFormat::Bc5Rg)
                } else {
                    (TextureFormat::EacRg11Unorm, TargetFormat::EacRg11)
                }
            }

            (CompressedFormat::Rgba, BasisKind::Uastc, _) => {
                if has_bc {
                    (TextureFormat::Bc7RgbaUnorm, TargetFormat::Bc7Rgba)
                } else {
                    (Self::WGPU_ASTC4X4_UNORM, TargetFormat::Astc4x4Rgba)
                }
            }
            (CompressedFormat::Rgba, BasisKind::Etc1s, Channels::Grey | Channels::Rgb) => {
                if has_bc {
                    (TextureFormat::Bc1RgbaUnorm, TargetFormat::Bc1Rgb)
                } else {
                    (TextureFormat::Etc2Rgb8Unorm, TargetFormat::Etc1Rgb)
                }
            }
            (CompressedFormat::Rgba, BasisKind::Etc1s, _) => {
                if has_bc {
                    (TextureFormat::Bc3RgbaUnorm, TargetFormat::Bc3Rgba)
                } else {
                    (TextureFormat::Etc2Rgba8Unorm, TargetFormat::Etc2Rgba)
                }
            }

            (CompressedFormat::RgbaSrgb, BasisKind::Uastc, _) => {
                if has_bc {
                    (TextureFormat::Bc7RgbaUnormSrgb, TargetFormat::Bc7Rgba)
                } else {
                    (Self::WGPU_ASTC4X4_UNORM_SRGB, TargetFormat::Astc4x4Rgba)
                }
            }
            (CompressedFormat::RgbaSrgb, BasisKind::Etc1s, Channels::Grey | Channels::Rgb) => {
                if has_bc {
                    (TextureFormat::Bc1RgbaUnormSrgb, TargetFormat::Bc1Rgb)
                } else {
                    (TextureFormat::Etc2Rgb8UnormSrgb, TargetFormat::Etc1Rgb)
                }
            }
            (CompressedFormat::RgbaSrgb, BasisKind::Etc1s, _) => {
                if has_bc {
                    (TextureFormat::Bc3RgbaUnormSrgb, TargetFormat::Bc3Rgba)
                } else {
                    (TextureFormat::Etc2Rgba8UnormSrgb, TargetFormat::Etc2Rgba)
                }
            }

            (CompressedFormat::Rgba, BasisKind::UastcHdr, _) => {
                if has_bc {
                    (TextureFormat::Bc6hRgbUfloat, TargetFormat::Bc6h)
                } else {
                    (TextureFormat::Rgb9e5Ufloat, TargetFormat::Rgb9e5)
                }
            }

            (CompressedFormat::R | CompressedFormat::Rg | CompressedFormat::RgbaSrgb, BasisKind::UastcHdr, _) => {
                return Err(TextureLoadError::Unsupported {
                    image: source.id(0),
                    reason: UnsupportedReason::HdrNotRgba,
                });
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use basisu::SourceFormat;

    use super::*;
    use crate::{
        load::{AlphaMode, ImageSources},
        probe::{ImageHeaderInfo, testing::IMAGE},
    };

    const MOBILE: CompressionSupport = CompressionSupport::ETC2.union(CompressionSupport::ASTC);

    const FORMATS: [CompressedFormat; 4] =
        [CompressedFormat::R, CompressedFormat::Rg, CompressedFormat::Rgba, CompressedFormat::RgbaSrgb];
    const KINDS: [BasisKind; 3] = [BasisKind::Etc1s, BasisKind::Uastc, BasisKind::UastcHdr];
    const CHANNELS: [Channels; 5] = [Channels::Grey, Channels::GreyAlpha, Channels::Rg, Channels::Rgb, Channels::Rgba];

    fn resolve(
        format: CompressedFormat,
        support: CompressionSupport,
        kind: BasisKind,
        channels: Channels,
    ) -> Result<(TextureFormat, TargetFormat), TextureLoadError> {
        format.resolve(support, kind, channels, ImageSource::Bytes(b""))
    }

    /// Checks what a request gives on a device with each family, and that BC is used where it has both.
    #[track_caller]
    fn check(
        format: CompressedFormat,
        kind: BasisKind,
        channels: &[Channels],
        bc: (TextureFormat, TargetFormat),
        mobile: (TextureFormat, TargetFormat),
    ) {
        for &channels in channels {
            for (support, expected) in [(CompressionSupport::BC, bc), (CompressionSupport::all(), bc), (MOBILE, mobile)]
            {
                let found = resolve(format, support, kind, channels).expect("there's a format for it");
                assert_eq!(found, expected, "{format:?} from {kind} with {channels:?}, on {support:?}");
            }
        }
    }

    #[test]
    fn one_and_two_channels_have_formats_of_their_own() {
        for kind in [BasisKind::Etc1s, BasisKind::Uastc] {
            let bc4 = (TextureFormat::Bc4RUnorm, TargetFormat::Bc4R);
            let r11 = (TextureFormat::EacR11Unorm, TargetFormat::EacR11);
            check(CompressedFormat::R, kind, &CHANNELS, bc4, r11);

            let bc5 = (TextureFormat::Bc5RgUnorm, TargetFormat::Bc5Rg);
            let rg11 = (TextureFormat::EacRg11Unorm, TargetFormat::EacRg11);
            check(CompressedFormat::Rg, kind, &CHANNELS, bc5, rg11);
        }
    }

    #[test]
    fn uastc_colour_ignores_its_channels() {
        let astc = |channel| TextureFormat::Astc { block: wgpu::AstcBlock::B4x4, channel };
        check(
            CompressedFormat::Rgba,
            BasisKind::Uastc,
            &CHANNELS,
            (TextureFormat::Bc7RgbaUnorm, TargetFormat::Bc7Rgba),
            (astc(wgpu::AstcChannel::Unorm), TargetFormat::Astc4x4Rgba),
        );
        check(
            CompressedFormat::RgbaSrgb,
            BasisKind::Uastc,
            &CHANNELS,
            (TextureFormat::Bc7RgbaUnormSrgb, TargetFormat::Bc7Rgba),
            (astc(wgpu::AstcChannel::UnormSrgb), TargetFormat::Astc4x4Rgba),
        );
        check(
            CompressedFormat::Rgba,
            BasisKind::UastcHdr,
            &CHANNELS,
            (TextureFormat::Bc6hRgbUfloat, TargetFormat::Bc6h),
            (TextureFormat::Rgb9e5Ufloat, TargetFormat::Rgb9e5),
        );
    }

    #[test]
    fn etc1s_colour_is_half_the_size_without_a_second_slice() {
        let opaque = [Channels::Grey, Channels::Rgb];
        check(
            CompressedFormat::Rgba,
            BasisKind::Etc1s,
            &opaque,
            (TextureFormat::Bc1RgbaUnorm, TargetFormat::Bc1Rgb),
            (TextureFormat::Etc2Rgb8Unorm, TargetFormat::Etc1Rgb),
        );
        check(
            CompressedFormat::RgbaSrgb,
            BasisKind::Etc1s,
            &opaque,
            (TextureFormat::Bc1RgbaUnormSrgb, TargetFormat::Bc1Rgb),
            (TextureFormat::Etc2Rgb8UnormSrgb, TargetFormat::Etc1Rgb),
        );

        // A file of two channels keeps the second where alpha goes, so it isn't opaque even though it has no alpha.
        let two_slices = [Channels::GreyAlpha, Channels::Rg, Channels::Rgba];
        check(
            CompressedFormat::Rgba,
            BasisKind::Etc1s,
            &two_slices,
            (TextureFormat::Bc3RgbaUnorm, TargetFormat::Bc3Rgba),
            (TextureFormat::Etc2Rgba8Unorm, TargetFormat::Etc2Rgba),
        );
        check(
            CompressedFormat::RgbaSrgb,
            BasisKind::Etc1s,
            &two_slices,
            (TextureFormat::Bc3RgbaUnormSrgb, TargetFormat::Bc3Rgba),
            (TextureFormat::Etc2Rgba8UnormSrgb, TargetFormat::Etc2Rgba),
        );
    }

    #[test]
    fn basisu_can_make_every_format_with_blocks_of_the_same_size() {
        for (format, kind, channels) in combinations() {
            let source = match kind {
                BasisKind::Etc1s => SourceFormat::Etc1s,
                BasisKind::Uastc => SourceFormat::UastcLdr,
                BasisKind::UastcHdr => SourceFormat::UastcHdr4x4,
            };
            for support in [CompressionSupport::BC, MOBILE] {
                let Ok((wgpu_format, target)) = resolve(format, support, kind, channels) else {
                    continue;
                };
                let context = format!("{format:?} from {kind} with {channels:?}: {wgpu_format:?} and {target:?}");
                assert!(basisu::is_format_supported(target, source), "{context}");
                let bytes = wgpu_format.block_copy_size(None).map(|bytes| bytes as usize);
                assert_eq!(bytes, Some(target.bytes_per_block_or_pixel()), "{context}");
                let is_srgb = wgpu_format.remove_srgb_suffix() != wgpu_format;
                assert_eq!(is_srgb, format == CompressedFormat::RgbaSrgb, "{context}");
            }
        }
    }

    #[test]
    fn alpha_only_matters_where_the_texture_keeps_it() {
        let file = |channels, is_premultiplied| ImageHeaderInfo { channels, is_premultiplied, ..IMAGE };
        let resolve = |format: CompressedFormat, required, header| {
            let sources = ImageSources::new([ImageSource::Bytes(b"")]);
            AlphaMode::resolve(required, format.mapping(), &[header], &sources).ok()
        };
        let (straight, premultiplied) = (Some(AlphaMode::Straight), Some(AlphaMode::Premultiplied));

        for format in [CompressedFormat::Rgba, CompressedFormat::RgbaSrgb] {
            assert_eq!(resolve(format, straight, file(Channels::Rgba, false)), straight);
            assert_eq!(resolve(format, premultiplied, file(Channels::Rgba, false)), None);
            assert_eq!(resolve(format, premultiplied, file(Channels::Rgba, true)), premultiplied);
            assert_eq!(resolve(format, straight, file(Channels::Rgba, true)), None);
            // An opaque file is both.
            assert_eq!(resolve(format, premultiplied, file(Channels::Rgb, false)), premultiplied);
        }
        for format in [CompressedFormat::R, CompressedFormat::Rg] {
            assert_eq!(resolve(format, premultiplied, file(Channels::Rgba, false)), premultiplied);
            // Dropping alpha doesn't undo what red was multiplied by.
            assert_eq!(resolve(format, straight, file(Channels::Rgba, true)), None);
        }
    }

    #[test]
    fn a_device_needs_a_whole_family() {
        for support in [CompressionSupport::empty(), CompressionSupport::ETC2, CompressionSupport::ASTC] {
            for (format, kind, channels) in combinations() {
                let error = resolve(format, support, kind, channels).expect_err("there's no whole family");
                assert!(
                    matches!(error, TextureLoadError::InvalidRequest(InvalidRequestReason::NoCompressedFormats)),
                    "{format:?} from {kind} on {support:?}: {error}"
                );
            }
        }
    }

    #[test]
    fn hdr_is_only_rgba() {
        for format in [CompressedFormat::R, CompressedFormat::Rg, CompressedFormat::RgbaSrgb] {
            for support in [CompressionSupport::BC, MOBILE] {
                let error = resolve(format, support, BasisKind::UastcHdr, Channels::Rgb).expect_err("it's HDR");
                assert!(
                    matches!(error, TextureLoadError::Unsupported { reason: UnsupportedReason::HdrNotRgba, .. }),
                    "{format:?} on {support:?}: {error}"
                );
            }
        }
    }

    /// Returns every request with every file it could be given.
    fn combinations() -> impl Iterator<Item = (CompressedFormat, BasisKind, Channels)> {
        FORMATS.into_iter().flat_map(|format| {
            KINDS.into_iter().flat_map(move |kind| CHANNELS.into_iter().map(move |channels| (format, kind, channels)))
        })
    }
}
