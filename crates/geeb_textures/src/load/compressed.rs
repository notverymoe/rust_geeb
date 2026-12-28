//! The load of a compressed file into a compressed texture: what it's asked for, and the steps to it.

mod descriptor;
mod format;
mod shape;
mod target;

#[cfg(test)]
mod tests;

pub use descriptor::CompressedLoadDescriptor;
pub use format::CompressedFormat;
use geeb_core_files::Files;
pub use target::CompressedTarget;

use crate::{
    error::{ImageError, InvalidRequestReason, TextureLoadError, UnsupportedReason},
    load::{compressed::shape::texture_bytes, prepare::load_image_bytes_and_probe},
    probe::{Encoding, Orientation},
};

use super::{AlphaMode, ImageSources, TextureData, TextureLoad, resolve_transfer_function, take_decode_turn};

use shape::resolve_shape;

/// Loads a file of Basis Universal into a compressed texture, in whichever format the device takes.
///
/// It's for textures as they ship, where [`load`](crate::load) is for working files. The blocks go from one compressed
/// format to another without becoming pixels, so there's no packing, converting or cutting up. The file is KTX2 in ETC1S,
/// UASTC or UASTC HDR, stored top row first, and its mip levels are all kept. KTX2 of plain pixels needs
/// [`load`](crate::load).
///
/// `files` is only needed for a file given by path. It's let go before the first wait, so a load never holds up the
/// cart's exit.
///
/// Await it in a job. It yields after every few rows of a UASTC image, but an ETC1S image can't be split, so a large one
/// is a longer stretch on web's one thread. Dropping it stops it at its next yield. It takes turns with every other
/// load, so don't start one and then leave it neither polled nor dropped, since the others wait behind it.
///
/// # Errors
///
/// Returns the first problem found. See [`TextureLoadError`] for the four kinds. A device with neither BC, nor both ETC2
/// and ASTC, turned on is [`InvalidRequestReason::NoCompressedFormats`].
pub async fn load_compressed(
    files: Option<Files>,
    descriptor: CompressedLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    let CompressedLoadDescriptor { limits, target, format, alpha_mode, transfer_function, source } =
        descriptor.validate(files.is_some())?;

    let mut images = load_image_bytes_and_probe(files, &[source]).await?;
    let (src, header) = images.swap_remove(0);
    let encoding = match header.encoding {
        Encoding::Basis(encoding) => encoding,
        Encoding::Pixels(_) => {
            return Err(ImageError::Unsupported(UnsupportedReason::PixelEncoding(header.kind)).at(source.id(0)));
        }
    };
    if header.is_animated {
        return Err(ImageError::Unsupported(UnsupportedReason::Animated).at(source.id(0)));
    }
    if header.orientation != Orientation::Upright {
        return Err(ImageError::unsupported("it isn't stored top row first and left to right, and compressed blocks can't be turned; export it that way").at(source.id(0)));
    }

    let (format_wgpu, target_basis) = format.resolve(limits.compressed_formats, encoding, header.channels, source)?;
    if format == CompressedFormat::Rg && !header.channels.uses_basis_alpha() {
        log::warn!(
            "The second channel of {} will be 1 everywhere: Basis reads it from alpha, and the file has none",
            source.id(0)
        );
    }
    let shape = resolve_shape(&limits, target, format_wgpu, &header, source)?;

    let (headers, sources) = ([header], ImageSources::new([source]));
    let alpha_mode = AlphaMode::resolve(alpha_mode, format.mapping(), &headers, &sources)?;
    let transfer_function = resolve_transfer_function(transfer_function, format.mapping(), &headers, &sources)?;

    let dst_len = texture_bytes(shape, format_wgpu);
    // The limits can be raised past what an allocation can be, which is half of the address space.
    let largest = dst_len.max(header.transient_bytes);
    if isize::try_from(largest).is_err() {
        return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::TooLarge(largest)));
    }

    // Held until the texture is done, since that's as long as what it takes is in memory.
    let _turn = take_decode_turn().await;
    let mut data = TextureData::new(dst_len as usize);
    let decoded =
        crate::decode::fmt_ktx2_basisu::decode(data.bytes_mut().await, &src, target_basis, &header, shape).await;
    decoded.map_err(|error| error.at(source.id(0)))?;

    Ok(TextureLoad {
        format: format_wgpu,
        target: target.into(),
        size: shape.size,
        mip_levels: shape.mip_levels,
        alpha_mode,
        transfer_function,
        grid: shape.grid,
        data,
    })
}
