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
//!   column run: `rd` (right and down, the default), or `ru` for a file stored bottom row first. `KTXanimData` marks the
//!   layers as an animation's frames.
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
    check_block_sides(data)?;
    check_key_values(data)?;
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
    // Only a compressed load takes Basis, and it doesn't make these. Past here, slices would pass for an array's layers.
    if is_3d && matches!(encoding, Encoding::Basis(_)) {
        return Err(ImageError::unsupported("it's a 3D texture, which compressed loads don't make"));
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
        is_animated: is_animated(&reader),
        mip_levels,
        mips_halve_depth: is_3d,
        supercompression,
        transient_bytes: if encoding == Encoding::Basis(BasisKind::Etc1s) {
            etc1s_transient_bytes([width, height, depth], channels)
        } else {
            ImageHeaderInfo::row_bytes(width, channels).saturating_add(history_bytes)
        },
    })
}

/// Checks that no descriptor gives a block a side of 256 pixels, which only a damaged file does.
///
/// Sides are stored less one, and `ktx2` panics as it adds it back to a byte of 255. Anything else that's wrong is left
/// for it to find.
fn check_block_sides(data: &[u8]) -> Result<(), ImageError> {
    /// What the descriptor that describes pixels starts with: its vendor and type, which are 0, and its version.
    const BASIC: [u8; 6] = [0, 0, 0, 0, 2, 0];

    let field = |start: usize| {
        let bytes = data.get(start..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes) as usize)
    };
    let (Some(start), Some(length)) = (field(48), field(52)) else { return Ok(()) };
    // The first 4 bytes are the length again.
    let mut descriptors = data.get(start..).and_then(|rest| rest.get(4..length)).unwrap_or_default();

    while let Some(&[_, _, _, _, _, _, low, high]) = descriptors.first_chunk() {
        let Some((descriptor, rest)) = descriptors.split_at_checked(u16::from_le_bytes([low, high]).into()) else {
            break;
        };
        if descriptor.is_empty() {
            break;
        }
        if descriptor.starts_with(&BASIC) && descriptor.get(12..16).is_some_and(|sides| sides.contains(&255)) {
            return Err(ImageError::malformed("its descriptor gives blocks a side of 256 pixels"));
        }
        descriptors = rest;
    }
    Ok(())
}

/// Checks that every key/value entry ends inside its section.
///
/// `ktx2` rounds an entry's end up to 4 bytes without checking, so on web, a length near 4 GiB wraps round to 0 and it
/// reads the same entry for ever.
fn check_key_values(data: &[u8]) -> Result<(), ImageError> {
    let field = |bytes: &[u8]| bytes.first_chunk().map(|bytes| u32::from_le_bytes(*bytes) as usize);
    let index = |start: usize| data.get(start..).and_then(field);
    let (Some(start), Some(length)) = (index(56), index(60)) else { return Ok(()) };
    let mut entries = data.get(start..).and_then(|rest| rest.get(..length)).unwrap_or_default();

    while let Some(length) = field(entries) {
        let rest = &entries[4..];
        if length > rest.len() {
            return Err(ImageError::malformed("its key/value data has an entry that goes past its end"));
        }
        // Entries are padded, though the last one may not be.
        entries = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    Ok(())
}

/// Returns the window a Zstandard frame's descriptor byte stands for, which is an exponent and eighths. It's how far
/// back the frame can refer.
pub(crate) const fn zstd_window(descriptor: u8) -> u64 {
    let base = 1_u64 << (10 + (descriptor >> 3));
    base + base / 8 * (descriptor & 7) as u64
}

/// Returns about how much memory unpacking a Zstandard frame of `unpacked` bytes takes, which is what it can refer back to.
fn zstd_history_bytes(frame: &[u8], unpacked: u64) -> u64 {
    // After the magic number, a byte of flags, and then the window's size, unless the flags say the window is all of the
    // data.
    let window = match frame {
        [0x28, 0xB5, 0x2F, 0xFD, flags, window, ..] if flags & 0x20 == 0 => zstd_window(*window),
        _ => u64::MAX,
    };
    // The decoder keeps it in a power of two, which it doubles as it fills up, with the last one still there.
    let kept = window.min(unpacked);
    kept.checked_next_power_of_two().map_or(u64::MAX, |buffer| buffer + buffer / 2)
}

/// Returns about how many bytes transcoding ETC1S takes, which does a whole image at once.
fn etc1s_transient_bytes([width, height, images]: [u32; 3], channels: Channels) -> u64 {
    let blocks = u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4));
    // 4 bytes of indices for each block of a slice. Alpha is a slice of its own.
    let indices = if channels.uses_basis_alpha() { 8 } else { 4 };
    // Only the first image is written in place. The rest are copied in, at up to 16 bytes a block.
    let copy = if images > 1 { 16 } else { 0 };
    blocks.saturating_mul(indices + copy)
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

/// Returns whether the file's layers are the frames of an animation, going by its key.
///
/// ETC1S video can lack the key, and only its frames' own flags show it then. Those aren't read here, but basisu checks
/// them and won't transcode it.
fn is_animated<Data: AsRef<[u8]>>(reader: &Reader<Data>) -> bool {
    reader.key_value_data().any(|(key, _)| key == "KTXanimData")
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
                // It keeps G in alpha, where it's compressed separately from R.
                5 => Channels::Rg,
                // This has R and G side by side, and nothing in alpha, so it's the same as colour to a transcoder.
                6 => Channels::Rgb,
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
