//! Probes KTX2 files.
//!
//! A KTX2 file is little-endian, and nearly everything the probe needs is at fixed places at the start:
//!
//! - **The identifier,** 12 bytes: `AB`, `KTX 20`, then `BB 0D 0A 1A 0A`.
//! - **The header:** the Vulkan format, the width, height and depth, the number of layers, faces and levels, and
//!   the supercompression scheme. A height, depth or layer count of 0 means the texture doesn't have that
//!   dimension, and a level count of 0 asks the loader to generate mips.
//! - **The index:** where the three sections below are, and then each level, largest first.
//! - **The data format descriptor (DFD)** describes the pixels again in more detail: the colour model, whether
//!   alpha is premultiplied, and a sample for each channel, with a label.
//! - **Key/value data,** such as the tool that wrote the file. `KTXswizzle` says how to read the channels:
//!   `rrrg` marks two channels as grey and alpha. `KTXorientation` says which way the first pixel's row and
//!   column run: `rd` (right and down, the default), or `ru` for a file stored bottom row first.
//! - **Supercompression global data,** which only ETC1S uses.
//! - **The levels,** smallest first. A cubemap's six faces sit one after another within each level.
//!
//! There are three kinds of contents, and the probe takes the first two:
//!
//! - **Plain pixels,** in an uncompressed Vulkan format.
//! - **Basis Universal,** which is transcoded to whichever compressed format the GPU has. ETC1S and UASTC files
//!   leave the Vulkan format undefined and are known by the DFD's colour model. UASTC HDR is also valid ASTC
//!   HDR, so it carries that format, and only the colour model tells the two apart.
//! - **A GPU's own compressed format,** such as BC7.
//!
//! Supercompression is on top of any of these: each level can be packed with Zstandard or zlib. ETC1S always
//! uses its own scheme, `BasisLZ`.

use ktx2::{
    ColorModel, Format as KtxFormat, Reader, SupercompressionScheme, TransferFunction as KtxTransferFunction,
    dfd::{Basic, Block, DataFormatFlags},
};

use crate::error::ImageError;

use super::{
    BasisKind, ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType,
    Supercompression, TransferFunction,
};

pub(crate) fn probe(data: &[u8]) -> Result<ImageHeaderInfo, ImageError> {
    let reader = Reader::new(data).map_err(|error| ImageError::malformed(error.to_string()))?;
    let header = reader.header();
    let descriptor = reader.dfd_blocks().iter().find_map(|block| match block {
        Block::Basic(descriptor) => Some(descriptor),
        Block::Unknown { .. } => None,
    });

    let (encoding, mut channels) = descriptor
        .and_then(|descriptor| probe_basis(header.format, descriptor))
        .or_else(|| probe_pixels(header.format?))
        .ok_or_else(|| {
            let color_model = descriptor.and_then(|descriptor| descriptor.color_model);
            ImageError::unsupported(match (header.format, color_model) {
                (Some(format), _) => format!("it's stored as {format:?}"),
                (None, Some(model)) => format!("it names no format, and its colour model is {model:?}"),
                (None, None) => "it names no format or colour model".to_owned(),
            })
        })?;
    // Two channels are taken as data unless the file says otherwise.
    if channels == Channels::Rg && matches!(encoding, Encoding::Pixels(PixelEncoding { .. })) && is_grey_alpha(&reader)
    {
        channels = Channels::GreyAlpha;
    }

    let supercompression = match header.supercompression_scheme {
        None => None,
        Some(SupercompressionScheme::Zstandard) => Some(Supercompression::Zstd),
        Some(SupercompressionScheme::ZLIB) => Some(Supercompression::Zlib),
        // Every ETC1S file uses this one, and transcoding undoes it.
        Some(SupercompressionScheme::BasisLZ) if encoding == Encoding::Basis(BasisKind::Etc1s) => None,
        Some(scheme) => return Err(ImageError::unsupported(format!("its levels are packed with {scheme:?}"))),
    };

    let width = header.pixel_width;
    // A 1D texture's height is 0.
    let height = header.pixel_height.max(1);

    match header.face_count {
        1 => {}
        6 if width == height => {}
        6 => return Err(ImageError::malformed(format!("it's a cubemap, but its faces are {width}×{height}"))),
        faces => return Err(ImageError::malformed(format!("it has {faces} faces, rather than 1 or 6"))),
    }

    // The depth is 0 for anything but a 3D texture, which can't have layers or faces.
    let is_3d = header.pixel_depth > 0;
    if is_3d && (header.layer_count > 0 || header.face_count > 1) {
        return Err(ImageError::unsupported("it's an array or cubemap of 3D textures"));
    }
    let depth = if is_3d {
        header.pixel_depth
    } else {
        // An array of cubemaps has every face of a layer before the next layer.
        let layers = header.layer_count.max(1);
        layers.checked_mul(header.face_count).ok_or_else(|| ImageError::malformed(format!("it has {layers} layers")))?
    };

    // 0 asks for mips to be generated, which is the cart's decision. The file holds one level then.
    let mip_levels = header.level_count.max(1);
    // Halving stops once every side that halves is 1.
    let most_levels = width.max(height).max(header.pixel_depth).ilog2() + 1;
    if mip_levels > most_levels {
        return Err(ImageError::malformed(format!(
            "it has {mip_levels} mip levels, but one its size has at most {most_levels}"
        )));
    }

    let mut history_bytes = 0;
    for (index, level) in (0..).zip(reader.levels()) {
        let halve = |side: u32| (side >> index).max(1);
        let depth = if is_3d { halve(depth) } else { depth };
        let Some(expected) = level_bytes([halve(width), halve(height), depth], encoding, channels) else { break };
        let found = if supercompression.is_some() { level.uncompressed_byte_length } else { level.data.len() as u64 };
        if found != expected {
            return Err(ImageError::malformed(format!(
                "its mip level {index} is {found} bytes, rather than {expected}"
            )));
        }
        if supercompression == Some(Supercompression::Zstd) {
            history_bytes = history_bytes.max(zstd_history_bytes(level.data, expected));
        }
    }

    Ok(ImageHeaderInfo {
        kind: ImageKind::Ktx2,
        width,
        height,
        depth,
        orientation: orientation(&reader),
        channels,
        encoding,
        transfer_function: reader.transfer_function().and_then(transfer_function),
        is_premultiplied: channels.alpha()
            && descriptor.is_some_and(|descriptor| descriptor.flags.contains(DataFormatFlags::ALPHA_PREMULTIPLIED)),
        is_animated: false,
        mip_levels,
        mips_halve_depth: is_3d,
        supercompression,
        transient_bytes: ImageHeaderInfo::row_bytes(width, channels).saturating_add(history_bytes),
    })
}

/// Returns about how much memory unpacking a Zstandard frame of `unpacked` bytes takes, which is what it can refer back to.
fn zstd_history_bytes(frame: &[u8], unpacked: u64) -> u64 {
    // After the magic number, a byte of flags, and then the window's size as an exponent and eighths, unless the flags
    // say the window is all of the data.
    let window = match frame {
        [0x28, 0xB5, 0x2F, 0xFD, flags, window, ..] if flags & 0x20 == 0 => {
            let base = 1_u64 << (10 + (window >> 3));
            base + base / 8 * u64::from(window & 7)
        }
        _ => u64::MAX,
    };
    // The decoder keeps it in a power of two, which it doubles as it fills up, with the last one still there.
    let kept = window.min(unpacked);
    kept.checked_next_power_of_two().map_or(u64::MAX, |buffer| buffer + buffer / 2)
}

/// Returns how many bytes a level of this width, height and depth has once it's unpacked, or `None` for ETC1S,
/// which has no fixed size.
fn level_bytes(size: [u32; 3], encoding: Encoding, channels: Channels) -> Option<u64> {
    let [width, height, depth] = size.map(u64::from);
    let (unit_bytes, units) = match encoding {
        // Rows and images have no padding between them.
        Encoding::Pixels(PixelEncoding { bits_per_channel, .. }) => {
            (channels.count() * u32::from(bits_per_channel / 8), width * height)
        }
        // Every block of 4×4 pixels is 16 bytes.
        Encoding::Basis(BasisKind::Uastc | BasisKind::UastcHdr) => (16, width.div_ceil(4) * height.div_ceil(4)),
        Encoding::Basis(BasisKind::Etc1s) => return None,
    };
    Some(units.saturating_mul(depth).saturating_mul(unit_bytes.into()))
}

/// Returns the orientation the file gives, or upright if it gives none.
fn orientation<Data: AsRef<[u8]>>(reader: &Reader<Data>) -> Orientation {
    let value = reader.key_value_data().find_map(|(key, value)| (key == "KTXorientation").then_some(value));
    match value {
        Some([b'l', b'u', ..]) => Orientation::Rotate180,
        Some([b'l', ..]) => Orientation::FlipX,
        Some([_, b'u', ..]) => Orientation::FlipY,
        _ => Orientation::Upright,
    }
}

/// Returns whether the file says its two channels are grey and alpha.
fn is_grey_alpha<Data: AsRef<[u8]>>(reader: &Reader<Data>) -> bool {
    reader.key_value_data().any(|(key, value)| key == "KTXswizzle" && value.starts_with(b"rrrg"))
}

/// Returns an uncompressed format's layout, or `None` if it's compressed or not one that can be converted.
fn probe_pixels(format: KtxFormat) -> Option<(Encoding, Channels)> {
    let (bits_per_channel, sample_type, channels) = match format {
        KtxFormat::R8_UNORM | KtxFormat::R8_SRGB => (8, SampleType::Uint, Channels::Grey),
        KtxFormat::R8G8_UNORM | KtxFormat::R8G8_SRGB => (8, SampleType::Uint, Channels::Rg),
        KtxFormat::R8G8B8_UNORM | KtxFormat::R8G8B8_SRGB | KtxFormat::B8G8R8_UNORM | KtxFormat::B8G8R8_SRGB => {
            (8, SampleType::Uint, Channels::Rgb)
        }
        KtxFormat::R8G8B8A8_UNORM | KtxFormat::R8G8B8A8_SRGB | KtxFormat::B8G8R8A8_UNORM | KtxFormat::B8G8R8A8_SRGB => {
            (8, SampleType::Uint, Channels::Rgba)
        }

        KtxFormat::R16_UNORM => (16, SampleType::Uint, Channels::Grey),
        KtxFormat::R16G16_UNORM => (16, SampleType::Uint, Channels::Rg),
        KtxFormat::R16G16B16_UNORM => (16, SampleType::Uint, Channels::Rgb),
        KtxFormat::R16G16B16A16_UNORM => (16, SampleType::Uint, Channels::Rgba),

        KtxFormat::R16_SFLOAT => (16, SampleType::Float, Channels::Grey),
        KtxFormat::R16G16_SFLOAT => (16, SampleType::Float, Channels::Rg),
        KtxFormat::R16G16B16_SFLOAT => (16, SampleType::Float, Channels::Rgb),
        KtxFormat::R16G16B16A16_SFLOAT => (16, SampleType::Float, Channels::Rgba),

        KtxFormat::R32_SFLOAT => (32, SampleType::Float, Channels::Grey),
        KtxFormat::R32G32_SFLOAT => (32, SampleType::Float, Channels::Rg),
        KtxFormat::R32G32B32_SFLOAT => (32, SampleType::Float, Channels::Rgb),
        KtxFormat::R32G32B32A32_SFLOAT => (32, SampleType::Float, Channels::Rgba),

        _ => return None,
    };

    let channel_order = match format {
        KtxFormat::B8G8R8_UNORM | KtxFormat::B8G8R8_SRGB | KtxFormat::B8G8R8A8_UNORM | KtxFormat::B8G8R8A8_SRGB => {
            ChannelOrder::Bgr
        }
        _ => ChannelOrder::Rgb,
    };

    Some((Encoding::Pixels(PixelEncoding { bits_per_channel, sample_type, channel_order }), channels))
}

/// Returns which kind of Basis file this is and its channels, or `None` if it isn't one.
fn probe_basis(format: Option<KtxFormat>, descriptor: &Basic) -> Option<(Encoding, Channels)> {
    /// UASTC HDR's 4x4 colour model, which `ktx2` has no name for.
    const UASTC_HDR_4X4: u8 = 167;

    let color_model = descriptor.color_model?;
    let mut labels = descriptor.sample_information.iter().map(|sample| sample.channel_type);
    // ETC1S has a sample for each of its one or two slices, and the others have a single one.
    let labels = (labels.next()?, labels.next());

    // The labels are the Khronos Data Format specification's, and differ between the two models.
    let (kind, channels) = match (color_model, format) {
        (ColorModel::ETC1S, None) => (
            BasisKind::Etc1s,
            match labels {
                (0, None) => Channels::Rgb,
                (0, Some(15)) => Channels::Rgba,
                (3, None) => Channels::Grey,
                (3, Some(15)) => Channels::GreyAlpha,
                (3, Some(4)) => Channels::Rg,
                _ => return None,
            },
        ),
        (ColorModel::UASTC, None) => (
            BasisKind::Uastc,
            match labels.0 {
                0 => Channels::Rgb,
                3 => Channels::Rgba,
                4 => Channels::Grey,
                // The first keeps G in alpha, where it's compressed separately from R.
                5 | 6 => Channels::Rg,
                _ => return None,
            },
        ),
        // These are also valid ASTC HDR files, so they carry its format. They never have alpha.
        (model, Some(KtxFormat::ASTC_4x4_SFLOAT_BLOCK)) if model.value() == UASTC_HDR_4X4 => {
            (BasisKind::UastcHdr, Channels::Rgb)
        }
        _ => return None,
    };

    Some((Encoding::Basis(kind), channels))
}

/// Returns the transfer function for one of the Khronos Data Format specification's, or `None` for the rare ones.
fn transfer_function(found: KtxTransferFunction) -> Option<TransferFunction> {
    match found {
        KtxTransferFunction::Linear => Some(TransferFunction::Linear),
        KtxTransferFunction::SRGB => Some(TransferFunction::Srgb),
        KtxTransferFunction::ITU => Some(TransferFunction::Bt709),
        KtxTransferFunction::BT1886 => Some(TransferFunction::Gamma(2.4)),
        KtxTransferFunction::DCIP3 => Some(TransferFunction::Gamma(2.6)),
        KtxTransferFunction::PQEOTF => Some(TransferFunction::Pq),
        KtxTransferFunction::HLGOETF => Some(TransferFunction::Hlg),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
mod tests;
