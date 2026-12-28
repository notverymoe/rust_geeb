//! The first step of every load: getting its files into memory and probing them.

use std::borrow::Cow;

use geeb_core_files::Files;
use geeb_core_jobs::yield_if_due;

use crate::{
    error::{InvalidRequestReason, TextureLoadError},
    load::ImageSource,
    probe::ImageHeaderInfo,
};

/// Reads the images given by path, and probes them all. They come back in the order they were given.
///
/// Every read is queued before any is awaited, so they overlap where they can, and images already in memory are probed
/// in the meantime. `files` is let go before the first wait.
///
/// # Errors
///
/// Returns [`InvalidRequestReason::NoFiles`] for a path without `files`, and otherwise the first read or probe to fail.
pub(crate) async fn load_image_bytes_and_probe<'a>(
    files: Option<Files>,
    sources: &[ImageSource<'a>],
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
            *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources[i].id(i)))?);
            yield_if_due().await;
        }
    }

    // Await on all pending reads
    for (i, read) in read {
        let (data, header) = &mut entries[i];
        *data = Cow::Owned(read.await?);
        *header = Some(ImageHeaderInfo::probe(data).map_err(|error| error.at(sources[i].id(i)))?);
        yield_if_due().await;
    }

    Ok(entries.into_iter().map(|(data, header)| (data, header.unwrap())).collect::<Vec<_>>())
}
