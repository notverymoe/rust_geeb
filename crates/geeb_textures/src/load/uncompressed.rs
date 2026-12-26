//! The load of images into a texture of pixels: what it's asked for, what it gives, and the steps between.

use std::{borrow::Cow, io::Cursor};

use geeb_core_files::Files;
use geeb_core_jobs::yield_if_due;

use crate::{
    decode::placement::Placement,
    error::{ImageError, InvalidRequestReason, TextureLoadError, UnsupportedReason},
    probe::{Encoding, ImageHeaderInfo, ImageKind},
};

mod descriptor;
mod format;
mod target;

#[cfg(test)]
mod tests;

use super::{
    AlphaMode, ImageSource, ImageSources, TextureData, TextureLoad, TextureShape, resolve_transfer_function,
    take_decode_turn,
};

pub use descriptor::TextureLoadDescriptor;
pub use format::Format;
pub use target::Target;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use super::texture::Frame;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use crate::web::{
    choice,
    image::{BrowserImage, Refusal},
};

/// Loads images into a texture, all of them read and checked before any is decoded.
///
/// `files` is only needed for images given by path. It's let go before the first wait, so a load never holds up the
/// cart's exit.
///
/// On web, the browser decodes the images it can, away from the page's thread, and keeps their pixels until
/// [`TextureData::read`]. [`TextureLoadDescriptor::with_browser_decoding`] turns that off.
///
/// Await it in a job. It yields between steps, but a few of GEEB's own decoders' can't be split: a whole WebP, a scan of
/// a progressive JPEG, a block of an `OpenEXR`, and parts of a large JPEG XL. Dropping it stops it at its next yield.
///
/// GEEB's decoders take turns: one load at a time on web, and natively one for each core but one. Memory stays near what
/// a single load takes however many there are, and they finish as soon. So don't start a load and then leave it
/// neither polled nor dropped, since the others wait behind it.
///
/// # Errors
///
/// Returns the first problem found. See [`TextureLoadError`] for the four kinds.
pub async fn load(
    files: Option<Files>,
    descriptor: TextureLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    #[cfg_attr(
        not(all(target_family = "wasm", target_os = "unknown")),
        allow(unused_variables, reason = "only web builds have a browser to decode in")
    )]
    let TextureLoadDescriptor { limits, target, format, alpha_mode, transfer_function, browser_decoding, sources } =
        descriptor.validate(files.is_some())?;

    let images = load_image_bytes_and_probe(files, &sources).await?;

    for (i, (_, header)) in images.iter().enumerate() {
        // Basis blocks can't be converted or packed, so they need the compressed load.
        if let Encoding::Basis(kind) = header.encoding {
            return Err(ImageError::Unsupported(UnsupportedReason::Basis(kind)).at(sources.id(i)));
        }
        if header.is_animated {
            return Err(ImageError::Unsupported(UnsupportedReason::Animated).at(sources.id(i)));
        }
    }

    let headers: Vec<_> = images.iter().map(|(_, header)| *header).collect();
    let shape = TextureShape::resolve(&limits, target, format, &headers, &sources)?;
    let alpha_mode = AlphaMode::resolve(alpha_mode, format.mapping(), &headers, &sources)?;
    let transfer_function = resolve_transfer_function(transfer_function, format.mapping(), &headers, &sources)?;

    let dst_len = shape.bytes(format);
    // The limits can be raised past what an allocation can be, which is half of the address space.
    let largest = headers.iter().map(|header| header.transient_bytes).fold(dst_len, u64::max);
    if isize::try_from(largest).is_err() {
        return Err(TextureLoadError::InvalidRequest(InvalidRequestReason::TooLarge(largest)));
    }
    let mut data = TextureData::new(dst_len as usize);
    // Held from GEEB's first decode to its last, so it covers the texture as well as what decoding takes.
    let mut turn = None;

    for (i, (src, header)) in images.iter().enumerate() {
        let placement = Placement::new(
            header.orientation,
            [header.width, header.height],
            shape.tile,
            shape.size[2],
            format.pixel_bytes(),
        );

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        if browser_decoding && let Some(mime) = choice::browser_type(header, src) {
            match BrowserImage::decode(mime, src, header).await {
                Ok(image) => {
                    data.add_frame(Frame { image, id: sources.id(i), format, placement });
                    continue;
                }
                // Another browser may well take it, so it's nothing to warn about.
                Err(Refusal::Type) => log::debug!("The browser doesn't decode {}, so GEEB does", header.kind),
                Err(Refusal::Failed(reason)) => {
                    log::warn!("The browser couldn't decode {}, so GEEB will: {reason}", sources.id(i));
                }
            }
        }

        if turn.is_none() {
            turn = Some(take_decode_turn().await);
        }
        let index = i as u8;
        let dst = data.bytes_mut().await;
        let decoded: Result<(), ImageError> = match header.kind {
            #[cfg(feature = "png")]
            ImageKind::Png => crate::decode::png::decode(dst, Cursor::new(src), format, placement, index).await,
            #[cfg(feature = "jpeg")]
            ImageKind::Jpeg => crate::decode::jpeg::decode(dst, src, format, header.channels, placement, index).await,
            #[cfg(feature = "webp")]
            ImageKind::WebP => crate::decode::webp::decode(dst, src, format, placement, index).await,
            #[cfg(feature = "radiance")]
            ImageKind::Radiance => crate::decode::radiance::decode(dst, src, format, placement, index).await,

            #[cfg(feature = "jxl")]
            ImageKind::JpegXl => crate::decode::jxl::decode(dst, src, format, header, placement, index).await,
            #[cfg(feature = "exr")]
            ImageKind::OpenExr => crate::decode::exr::decode(dst, src, format, header, shape, index).await,
            #[cfg(feature = "ktx2")]
            ImageKind::Ktx2 => crate::decode::ktx2::decode(dst, src, format, header, shape, index).await,

            #[cfg(not(all(
                feature = "png",
                feature = "webp",
                feature = "ktx2",
                feature = "jxl",
                feature = "exr",
                feature = "jpeg",
                feature = "radiance"
            )))]
            _ => unreachable!("the probe rejects formats that are turned off"),
        };
        decoded.map_err(|error| error.at(sources.id(i)))?;
    }

    Ok(TextureLoad {
        format: format.wgpu_format(),
        target,
        size: shape.size,
        mip_levels: shape.mip_levels,
        alpha_mode,
        transfer_function,
        grid: shape.grid,
        data,
    })
}

async fn load_image_bytes_and_probe<'a>(
    files: Option<Files>,
    sources: &ImageSources<'a>,
) -> Result<Vec<(Cow<'a, [u8]>, ImageHeaderInfo)>, TextureLoadError> {
    let mut entries = Vec::<(Cow<'_, [u8]>, Option<ImageHeaderInfo>)>::new();

    // Queue all reads, less latency than sequential awaits
    let mut read = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        match source {
            ImageSource::Bytes(bytes) => entries.push((Cow::Borrowed(bytes), None)),
            ImageSource::Path(path) => {
                let Some(files) = &files else {
                    let reason = InvalidRequestReason::NoFiles(path.to_relative_path_buf());
                    return Err(TextureLoadError::InvalidRequest(reason));
                };
                entries.push((Cow::Borrowed(&[]), None)); // Placeholder for fulfillment
                read.push((i, files.read_bytes(path)));
            }
        }
    }

    // Drop files now so we don't hold things up
    drop(files);

    // Probe for the image kind while we wait for reads
    for (i, (data, header)) in &mut entries.iter_mut().enumerate() {
        if header.is_none() && !read.iter().any(|(j, _)| i == *j) {
            *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources.id(i)))?);
            yield_if_due().await;
        }
    }

    // Await on all pending reads
    for (i, read) in read {
        let (data, header) = &mut entries[i];
        *data = Cow::Owned(read.await?);
        *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources.id(i)))?);
        yield_if_due().await;
    }

    Ok(entries.into_iter().map(|(data, header)| (data, header.unwrap())).collect::<Vec<_>>())
}
