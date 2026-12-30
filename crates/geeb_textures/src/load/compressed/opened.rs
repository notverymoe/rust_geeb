//! A file that's been opened: what's in it is known, and what texture it makes, but none of its mip levels are loaded.
//!
//! Every compressed load opens its file, and they differ in which levels they load, and when.

use std::{borrow::Cow, ops::Range};

use geeb_core_files::{Files, WeakFiles, path::Path};
use geeb_util_wgpu::BASE_SIDE;

use crate::{
    error::{ImageError, TextureLoadError},
    ktx2::part::FileStart,
    load::{ImageSource, Target, TextureShape, prepare::load_image_bytes_and_probe, zeroed},
    probe::ImageHeaderInfo,
};

use super::{CompressedLoadDescriptor, Resolved, shape::texture_bytes};

/// A file whose texture is known, and any of whose mip levels can be loaded.
pub(crate) struct OpenTexture<'a> {
    input: Input<'a>,
    source: ImageSource<'a>,
    start: FileStart,
    header: ImageHeaderInfo,

    pub(crate) target: Target,
    pub(crate) resolved: Resolved,
}

/// Where the mip levels come from.
enum Input<'a> {
    /// The whole file, in memory.
    Whole(Cow<'a, [u8]>),

    /// The cart's files, which aren't kept alive between reads.
    Parts {
        files: WeakFiles,
        path: &'a Path,

        /// The first bytes of the file, which hold all of a small one.
        first: Vec<u8>,
    },
}

impl<'a> OpenTexture<'a> {
    /// Opens a file by reading all of it, for a load that wants every level at once.
    pub(crate) async fn open_whole(
        files: Option<Files>,
        descriptor: CompressedLoadDescriptor<'a>,
    ) -> Result<Self, TextureLoadError> {
        let descriptor = descriptor.validate(files.is_some())?;
        let source = descriptor.source;
        let mut images = load_image_bytes_and_probe(files, &[source]).await?;
        let (file, header) = images.swap_remove(0);
        // Before its start is read, since it may not be KTX2.
        let resolved = descriptor.resolve(&header)?;
        let start = FileStart::new(&file, file.len() as u64).map_err(|error| error.at(source.id(0)))?;
        Ok(Self { input: Input::Whole(file), source, start, header, target: descriptor.target.into(), resolved })
    }

    /// Opens a file by reading only its start, unless it's already in memory. `None` if the cart's files are gone, as
    /// they are at its exit, which leaves nothing to load for.
    pub(crate) async fn open(
        files: Option<WeakFiles>,
        descriptor: CompressedLoadDescriptor<'a>,
    ) -> Result<Option<Self>, TextureLoadError> {
        let descriptor = descriptor.validate(files.is_some())?;
        // A path without files isn't valid, so what's left is in memory.
        let (ImageSource::Path(path), Some(files)) = (descriptor.source, files) else {
            return Self::open_whole(None, descriptor).await.map(Some);
        };
        let source = descriptor.source;
        let damaged = |error: ImageError| error.at(source.id(0));

        let Some((mut first, mut file_length)) = read(&files, path, 0..FileStart::FIRST_READ).await? else {
            return Ok(None);
        };
        if !first.starts_with(&ktx2::MAGIC) {
            // This load can't take it, but what it is can need all of it to tell, or it'd pass for one that's cut short.
            let Some(files) = files.upgrade() else { return Ok(None) };
            return Self::open_whole(Some(files), descriptor).await.map(Some);
        }
        let length = FileStart::length(&first).map_err(damaged)?;
        if length > first.len() as u64 {
            // It can't be longer than the file, however large it says it is.
            let Some(all) = read(&files, path, 0..length).await? else { return Ok(None) };
            (first, file_length) = all;
        }
        let start = FileStart::new(&first, file_length).map_err(damaged)?;
        let header = start.probe().map_err(damaged)?;
        let resolved = descriptor.resolve(&header)?;
        let input = Input::Parts { files, path, first };
        Ok(Some(Self { input, source, start, header, target: descriptor.target.into(), resolved }))
    }

    /// Returns how many mip levels the texture has, which are counted from its largest. The file can have larger ones
    /// that are left out.
    pub(crate) const fn levels(&self) -> u32 {
        self.resolved.shape.mip_levels
    }

    /// Returns which of the file's levels these are.
    const fn in_file(&self, levels: &Range<u32>) -> Range<u32> {
        let first = self.resolved.first_level;
        first + levels.start..first + levels.end
    }

    /// Returns the largest level of up to [`BASE_SIDE`] pixels a side, or if there's none, the smallest.
    pub(crate) fn base(&self) -> u32 {
        let [width, height, _] = self.resolved.shape.size;
        let is_small = |level: &u32| (width.max(height) >> level) <= BASE_SIDE;
        (0..self.levels()).find(is_small).unwrap_or(self.levels() - 1)
    }

    /// Returns the file's bytes for these levels, still packed, reading them if they aren't in memory. `None` if the
    /// cart's files are gone.
    ///
    /// # Errors
    ///
    /// Returns an error if the file isn't as long as it was when it was opened, so that it's another one now.
    pub(crate) async fn read(&self, levels: Range<u32>) -> Result<Option<Cow<'_, [u8]>>, TextureLoadError> {
        let place = self.start.place(self.in_file(&levels));
        // Every level is inside the file, which was checked as it was opened.
        let in_memory = |bytes| -> Option<&[u8]> { <[u8]>::get(bytes, place.start as usize..place.end as usize) };
        let (files, path) = match &self.input {
            Input::Whole(file) => return Ok(in_memory(file).map(Cow::Borrowed)),
            Input::Parts { first, .. } if place.end <= first.len() as u64 => {
                return Ok(in_memory(first).map(Cow::Borrowed));
            }
            Input::Parts { files, path, .. } => (files, path),
        };
        let Some((bytes, file_length)) = read(files, path, place.clone()).await? else { return Ok(None) };
        if file_length != self.start.file_length() || bytes.len() as u64 != place.end - place.start {
            return Err(self.damaged(ImageError::malformed("it changed while it was being loaded")));
        }
        Ok(Some(Cow::Owned(bytes)))
    }

    /// Transcodes these levels, given what [`read`](Self::read) returned for them. They're tightly packed, largest
    /// first.
    pub(crate) async fn transcode(&self, levels: Range<u32>, blocks: &[u8]) -> Result<Vec<u8>, TextureLoadError> {
        let part;
        let file = match &self.input {
            // There's no need to take it apart.
            Input::Whole(file) if self.in_file(&levels) == (0..self.start.levels()) => &file[..],
            _ => {
                part = self.start.file_of(self.in_file(&levels), blocks).map_err(|error| self.damaged(error))?;
                &part
            }
        };
        // As if the largest of them were the whole texture's.
        let Resolved { format, target_basis, shape, .. } = self.resolved;
        let [width, height, layers] = shape.level_size(levels.start);
        let shape = TextureShape {
            size: [width, height, layers],
            tile: [width, height],
            mip_levels: levels.len() as u32,
            ..shape
        };
        let mut data = zeroed(texture_bytes(shape, format) as usize).await;
        let decoded = crate::ktx2::basis::decode(&mut data, file, target_basis, &self.header, shape).await;
        decoded.map_err(|error| self.damaged(error))?;
        Ok(data)
    }

    /// Returns the load's error for something wrong with the file.
    fn damaged(&self, error: ImageError) -> TextureLoadError {
        error.at(self.source.id(0))
    }
}

/// Reads what a file has of `range`, and its whole length, or `None` if the cart's files are gone.
async fn read(files: &WeakFiles, path: &Path, range: Range<u64>) -> Result<Option<(Vec<u8>, u64)>, TextureLoadError> {
    let Some(files) = files.upgrade() else { return Ok(None) };
    let read = files.read_range(path, range);
    // Before the wait, so this doesn't hold up the cart's exit.
    drop(files);
    let read = read.await?;
    Ok(Some((read.bytes, read.file_length)))
}
