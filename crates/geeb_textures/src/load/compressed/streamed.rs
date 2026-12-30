//! A load that hands a texture over with its small mip levels, and sends the larger ones after it.

use std::sync::{Arc, Weak, mpsc};

use geeb_core_files::{Files, WeakFiles};
use geeb_util_wgpu::{LevelReceiver, TextureUpload, TextureUploadError, level_channel};

use crate::{
    error::TextureLoadError,
    load::{
        AlphaMode, ImageSource, OwnedImageSource, Target, TextureLoad, take_decode_turn, take_late_decode_turn,
        take_late_level_turn, texture_descriptor,
    },
    probe::TransferFunction,
};

use super::{CompressedLoadDescriptor, OpenTexture};

/// A texture with only its small mip levels loaded, and the rest on their way, from [`load_streamed`] or
/// [`load_streamed_or`](crate::load_streamed_or).
#[derive(Debug)]
pub struct StreamedTexture {
    /// The texture's format, which suits the device.
    pub format: wgpu::TextureFormat,

    /// The kind of texture the load asked for.
    pub target: Target,

    /// The width, height, and layers of the largest mip level, loaded or not.
    pub size: [u32; 3],

    /// How many mip levels there are, those still to come included.
    pub mip_levels: u32,

    /// The largest mip level that's in `data`, which is 0 if that's all of them.
    pub first_level: u32,

    /// Whether colour is multiplied by alpha.
    pub alpha_mode: AlphaMode,

    /// What the file says its colour values stand for, or `None` if it doesn't say.
    pub transfer_function: Option<TransferFunction>,

    /// The columns and rows of tiles it was cut from, or `[1, 1]` if it wasn't, as in [`TextureLoad::grid`]. Only a
    /// fallback can have more.
    pub grid: [u32; 2],

    /// The blocks of `first_level` and every smaller one, tightly packed, largest first, and within each its layers.
    /// They're pixels if it's a fallback that isn't compressed.
    pub data: Box<[u8]>,

    /// Where the others arrive, one at a time from the next one up.
    pub later: LevelReceiver,
}

impl StreamedTexture {
    /// Returns what to create the texture with, at its full size, for sampling it in a shader.
    ///
    /// It's as [`TextureLoad::descriptor`] is, but to change anything, give the rest to
    /// [`TextureUpload::with_later_levels`] with [`data`](Self::data) and [`later`](Self::later).
    #[must_use]
    pub const fn descriptor<'a>(&self, label: &'a str) -> wgpu::TextureDescriptor<'a> {
        texture_descriptor(self.target, self.size, self.mip_levels, self.format, label)
    }

    /// Creates the texture on the GPU as [`descriptor`](Self::descriptor) says, and returns its upload, which takes the
    /// larger mip levels as they're loaded.
    ///
    /// # Errors
    ///
    /// Returns an error if [`data`](Self::data) was changed to another length since it was loaded.
    pub fn into_upload(self, device: &wgpu::Device, label: &str) -> Result<TextureUpload, TextureUploadError> {
        TextureUpload::with_later_levels(device, &self.descriptor(label), self.data, self.later)
    }
}

/// A whole texture is one with nothing still to come.
impl From<TextureLoad> for StreamedTexture {
    fn from(texture: TextureLoad) -> Self {
        let TextureLoad { format, target, size, mip_levels, alpha_mode, transfer_function, grid, data } = texture;
        let (_, later) = level_channel();
        Self { format, target, size, mip_levels, first_level: 0, alpha_mode, transfer_function, grid, data, later }
    }
}

/// Loads a file of Basis Universal as [`load_compressed`](crate::load_compressed) does, but hands the texture over as
/// soon as its small mip levels are there, and goes on to load the larger ones.
///
/// It returns where the texture arrives, and the future that loads it, to run as a job:
///
/// ```ignore
/// let stream = ctx.spawn_detached(|job| load_streamed(Some(job.files()), descriptor));
///
/// // Each tick:
/// while let Some(result) = self.stream.try_next() {
///     match result {
///         Ok(texture) => self.uploads.push(wall, 0, texture.into_upload(ctx.device(), "wall")?),
///         Err(error) => log::error!("the wall can't be loaded: {error}"),
///     }
/// }
/// ```
///
/// The base is every level of up to [`BASE_SIDE`](geeb_util_wgpu::BASE_SIDE) pixels a side, or only the smallest if
/// that's larger. For a texture of 2048² that's a sixteenth of the file and of the work. Each larger level then goes to
/// the texture's upload on its own. A file with nothing larger is all base, so any file can be loaded this way.
///
/// A larger level waits for its turn behind every base that's waiting too, whichever load that's from. So with a job
/// for each of many textures, all of them can be shown before most are sharp, and natively they load side by side.
///
/// Only what's needed is read: the start of the file, the base, and each level as its turn comes. That takes
/// [`Files::read_range`], and a server that takes no range requests sends the whole file each time, where
/// [`load_compressed`](crate::load_compressed) would ask once. `files` is only needed for a file given by path. It isn't
/// held at all, so a load never holds up the cart's exit. The path is copied, and so is a file that's already in memory,
/// which has little to gain from this.
///
/// It stops by itself, so it can run without a handle. Until the texture has arrived, dropping the [`TextureStream`]
/// stops it, and after that, dropping the texture or its upload does. It finds out before each read and each decode. A
/// job that's cancelled in the meantime leaves the texture with the levels it has. The same goes for leaving the future
/// neither polled nor dropped as for [`load_compressed`](crate::load_compressed)'s.
///
/// # Errors
///
/// The stream gives the first problem found, as [`load_compressed`](crate::load_compressed) does, and nothing after it.
/// If the texture had arrived, it's usable, and only its larger levels are missing. A file that's replaced while it's
/// loading is damaged, if its length shows it. An error that nobody is left to take is logged.
pub fn load_streamed(
    files: Option<Files>,
    descriptor: CompressedLoadDescriptor<'_>,
) -> (TextureStream, impl Future<Output = ()> + Send + use<>) {
    let files = files.map(|files| files.downgrade());
    let source = OwnedImageSource::from(descriptor.source);
    let descriptor = descriptor.with_source(ImageSource::Bytes(&[]));
    let (sender, stream) = texture_stream();
    let load = async move {
        let descriptor = descriptor.with_source(source.borrow());
        sender.finish(load_parts(files, descriptor, || sender.is_wanted(), |base| sender.send(base)).await);
    };
    (stream, load)
}

/// Where a texture arrives from a [`load_streamed`] or a [`load_streamed_or`](crate::load_streamed_or).
#[derive(Debug)]
pub struct TextureStream {
    receiver: mpsc::Receiver<Result<StreamedTexture, TextureLoadError>>,

    /// Whether the load is over, and everything it gave has been taken.
    is_finished: bool,

    /// Tells the load that this is still here.
    _open: Arc<()>,
}

impl TextureStream {
    /// Takes what has arrived since the last time: the texture, once its small mip levels are there, or an error,
    /// which can also come after the texture. `None` if there's nothing new, or never will be.
    pub fn try_next(&mut self) -> Option<Result<StreamedTexture, TextureLoadError>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.is_finished = true;
                None
            }
        }
    }

    /// Returns whether the load is over, its larger levels included, as [`try_next`](Self::try_next) last found it.
    ///
    /// They may not all be uploaded yet. If neither a texture nor an error came, the job was cancelled, or the cart is
    /// exiting.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.is_finished
    }
}

/// The load's end of a [`TextureStream`].
pub(crate) struct TextureSender {
    sender: mpsc::Sender<Result<StreamedTexture, TextureLoadError>>,

    /// Whether the stream is still there, which the channel only tells when something is sent.
    is_open: Weak<()>,
}

/// Returns the two ends of a stream.
pub(crate) fn texture_stream() -> (TextureSender, TextureStream) {
    let (sender, receiver) = mpsc::channel();
    let open = Arc::new(());
    let is_open = Arc::downgrade(&open);
    (TextureSender { sender, is_open }, TextureStream { receiver, is_finished: false, _open: open })
}

impl TextureSender {
    /// Returns whether anyone is left to take a texture.
    pub(crate) fn is_wanted(&self) -> bool {
        self.is_open.strong_count() > 0
    }

    /// Hands a texture over. It's dropped if nobody wants it, which its own channel then shows.
    pub(crate) fn send(&self, texture: StreamedTexture) {
        let _ = self.sender.send(Ok(texture));
    }

    /// Gives the load's error, if it had one.
    pub(crate) fn finish(&self, result: Result<(), TextureLoadError>) {
        if let Err(error) = result
            && let Err(mpsc::SendError(Err(error))) = self.sender.send(Err(error))
        {
            log::warn!("A streamed texture stopped loading: {error}");
        }
    }
}

/// Loads a file, and gives its base to `on_base` and the larger levels to the texture's channel. It stops early once
/// `is_wanted` returns `false`, or the channel is closed.
async fn load_parts(
    files: Option<WeakFiles>,
    descriptor: CompressedLoadDescriptor<'_>,
    is_wanted: impl Fn() -> bool,
    on_base: impl FnOnce(StreamedTexture),
) -> Result<(), TextureLoadError> {
    if !is_wanted() {
        return Ok(());
    }
    match OpenTexture::open(files, descriptor).await? {
        Some(opened) => opened.load_parts(is_wanted, on_base).await,
        // The cart is exiting.
        None => Ok(()),
    }
}

impl OpenTexture<'_> {
    /// Loads the base, gives it to `on_base`, and then loads each larger level. It stops early where nobody wants more:
    /// up to the base, once `is_wanted` returns `false`, and after that, once the texture is dropped.
    pub(crate) async fn load_parts(
        self,
        is_wanted: impl Fn() -> bool,
        on_base: impl FnOnce(StreamedTexture),
    ) -> Result<(), TextureLoadError> {
        let base = self.base();
        let levels = base..self.levels();
        if !is_wanted() {
            return Ok(());
        }
        let Some(blocks) = self.read(levels.clone()).await? else { return Ok(()) };
        let turn = take_decode_turn().await;
        if !is_wanted() {
            return Ok(());
        }
        let data = self.transcode(levels, &blocks).await?;
        drop((turn, blocks));

        let (sender, later) = level_channel();
        on_base(StreamedTexture {
            format: self.resolved.format,
            target: self.target,
            size: self.resolved.shape.size,
            mip_levels: self.resolved.shape.mip_levels,
            first_level: base,
            alpha_mode: self.resolved.alpha_mode,
            transfer_function: self.resolved.transfer_function,
            grid: self.resolved.shape.grid,
            data: data.into_boxed_slice(),
            later,
        });

        for level in (0..base).rev() {
            let levels = level..level + 1;
            // Held from before the level is read, so that few of them are in memory at once.
            let _turn = take_late_level_turn().await;
            if !sender.is_wanted() {
                return Ok(());
            }
            let Some(blocks) = self.read(levels.clone()).await? else { return Ok(()) };
            let decode_turn = take_late_decode_turn().await;
            if !sender.is_wanted() {
                return Ok(());
            }
            let data = self.transcode(levels, &blocks).await?;
            drop(decode_turn);
            // The next turn finds out if nobody took it.
            let _ = sender.send(data);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
