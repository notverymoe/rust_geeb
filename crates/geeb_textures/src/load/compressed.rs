//! The load of a compressed file into a compressed texture: what it's asked for, and the steps to it.

mod descriptor;
mod fallback;
mod format;
mod opened;
mod shape;
mod streamed;
mod target;

#[cfg(test)]
mod tests;

pub use descriptor::CompressedLoadDescriptor;
pub use fallback::{load_compressed_or, load_streamed_or};
pub use format::CompressedFormat;
use geeb_core_files::Files;
pub use streamed::{StreamedTexture, TextureStream, load_streamed};
pub use target::CompressedTarget;

use crate::{
    error::{ImageError, InvalidRequestReason, TextureLoadError, UnsupportedReason},
    probe::{Encoding, ImageHeaderInfo, ImageKind, Orientation, TransferFunction},
};

use super::{AlphaMode, ImageSources, TextureLoad, TextureShape, resolve_transfer_function, take_decode_turn};

use opened::OpenTexture;
use shape::{first_level, resolve_shape, texture_bytes};

/// Loads a file of Basis Universal into a compressed texture, in whichever format the device takes.
///
/// It's for textures as they ship, where [`load`](crate::load) is for working files. The blocks go from one compressed
/// format to another without becoming pixels, so there's no packing, converting or cutting up. The file is KTX2 in ETC1S,
/// UASTC or UASTC HDR, stored top row first. Its mip levels are all kept, unless the request leaves out the largest
/// ([`with_max_side`](CompressedLoadDescriptor::with_max_side)). KTX2 of plain pixels needs [`load`](crate::load).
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
    OpenTexture::open_whole(files, descriptor).await?.load_whole().await
}

impl OpenTexture<'_> {
    /// Loads every mip level.
    async fn load_whole(self) -> Result<TextureLoad, TextureLoadError> {
        let levels = 0..self.levels();
        let blocks = self.read(levels.clone()).await?.expect("the whole file is in memory");
        // Held until the texture is done, since that's as long as what it takes is in memory.
        let _turn = take_decode_turn().await;
        let data = self.transcode(levels, &blocks).await?;
        Ok(TextureLoad {
            format: self.resolved.format,
            target: self.target,
            size: self.resolved.shape.size,
            mip_levels: self.resolved.shape.mip_levels,
            alpha_mode: self.resolved.alpha_mode,
            transfer_function: self.resolved.transfer_function,
            grid: self.resolved.shape.grid,
            data: data.into_boxed_slice(),
        })
    }
}

/// What a request comes to for a file, once its header is known.
struct Resolved {
    /// The texture's format, and what basisu transcodes to for it.
    format: wgpu::TextureFormat,
    target_basis: basisu::TargetFormat,

    shape: TextureShape,

    /// The file's mip level that's the texture's largest. The ones above it are left out.
    first_level: u32,

    alpha_mode: AlphaMode,
    transfer_function: Option<TransferFunction>,
}

impl CompressedLoadDescriptor<'_> {
    /// Returns what this comes to for a file with this header, having checked that the file can be loaded so.
    fn resolve(&self, header: &ImageHeaderInfo) -> Result<Resolved, TextureLoadError> {
        let Self { limits, target, format, alpha_mode, transfer_function, max_side, source } = *self;
        let encoding = match header.encoding {
            Encoding::Basis(encoding) => encoding,
            Encoding::Pixels(_) => return Err(plain_pixels(header.kind).at(source.id(0))),
        };
        if header.is_animated {
            return Err(ImageError::Unsupported(UnsupportedReason::Animated).at(source.id(0)));
        }
        if header.orientation != Orientation::Upright {
            return Err(ImageError::unsupported("it isn't stored top row first and left to right, and compressed blocks can't be turned; export it that way").at(source.id(0)));
        }

        let (format_wgpu, target_basis) =
            format.resolve(limits.compressed_formats, encoding, header.channels, source)?;
        if format == CompressedFormat::Rg && !header.channels.uses_basis_alpha() {
            log::warn!(
                "The second channel of {} will be 1 everywhere: Basis reads it from alpha, and the file has none",
                source.id(0)
            );
        }
        // From here on, it's as if the file had none of the levels that are left out. Only the estimate of what decoding
        // takes is still for its largest, so it's never too low.
        let first_level = first_level(header, max_side);
        let header = &ImageHeaderInfo {
            width: (header.width >> first_level).max(1),
            height: (header.height >> first_level).max(1),
            mip_levels: header.mip_levels - first_level,
            ..*header
        };
        let shape = resolve_shape(&limits, target, format_wgpu, header, source)?;

        let (headers, sources) = (std::slice::from_ref(header), ImageSources::new([source]));
        let alpha_mode = AlphaMode::resolve(alpha_mode, format.mapping(), headers, &sources)?;
        let transfer_function = resolve_transfer_function(transfer_function, format.mapping(), headers, &sources)?;

        // The limits can be raised past what an allocation can be, which is half of the address space.
        let largest = texture_bytes(shape, format_wgpu).max(header.transient_bytes);
        if isize::try_from(largest).is_err() {
            return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::TooLarge(largest)));
        }
        Ok(Resolved { format: format_wgpu, target_basis, shape, first_level, alpha_mode, transfer_function })
    }
}

/// Returns the error for a file of pixels.
const fn plain_pixels(kind: ImageKind) -> ImageError {
    ImageError::Unsupported(UnsupportedReason::PixelEncoding(kind))
}
