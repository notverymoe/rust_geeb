//! Uploading a texture over several frames: [`TextureUpload`].
//!
//! The data is packed as wgpu orders it, mip levels one after another from
//! the largest, and it's uploaded from its end. That gives two things for
//! nothing:
//!
//! - **The smallest levels arrive first,** so there's a blurry version to
//!   draw long before the largest, which is three quarters of the bytes.
//! - **Memory is given back as it goes,** since a vector can be cut short
//!   from its end without moving the rest.
//!
//! It also means that what's left is always the front of the data, so its
//! length alone says what to write next (`layout`).
//!
//! The larger levels don't have to be there yet. They can come through a
//! channel as they're loaded (`later`), each in front of what's left.

use std::ops::Range;

mod later;
mod layout;
mod queue;

use later::NoMoreLevels;
pub use later::{LevelReceiver, LevelSender, level_channel};
use layout::{Layout, Write};
pub use queue::{BASE_SIDE, ReadyTexture, TextureUploadQueue, UploadRate};

/// The most one call uploads, whatever it's asked for, or `None` natively.
///
/// On web this keeps Firefox from losing the device with "Out of memory". It
/// has wgpu refuse to go near the end of a memory heap, and uploads are
/// staged in one that's under 256 MiB on many GPUs, shared with every other
/// program, though wgpu could fall back to a larger one. Several frames'
/// staging can be alive at once, so this is far below what fails.
/// <https://github.com/gfx-rs/wgpu/issues/9745>
const MAX_CALL_BYTES: Option<usize> =
    if cfg!(all(target_family = "wasm", target_os = "unknown")) { Some(8 * 1024 * 1024) } else { None };

/// A texture being uploaded a part at a time, so a large one doesn't hold up
/// a frame.
///
/// Call [`write_next`](Self::write_next) once a frame until it gives the
/// finished texture:
///
/// ```ignore
/// if let Some(texture) = upload.write_next(ctx.queue(), 2 * 1024 * 1024) {
///     // Every level is there.
/// }
/// ```
///
/// Until then, [`ready_view`](Self::ready_view) gives a view of the levels
/// that are there already, smallest first. A texture with one level has
/// nothing to show before it's finished.
#[derive(Debug)]
pub struct TextureUpload {
    /// The texture, whose levels are filled from the smallest.
    texture: wgpu::Texture,

    /// How the texture is meant to be bound, or `None` for wgpu's guess.
    view_dimension: Option<wgpu::TextureViewDimension>,

    /// Where each level is in the data.
    layout: Layout,

    /// What has been loaded and not uploaded: the front of what was given, or
    /// of the last later level.
    data: Vec<u8>,

    /// Where `data` starts in the layout, which is past the levels that aren't
    /// loaded yet.
    data_start: usize,

    /// Where those come from, until no more will.
    later: Option<LevelReceiver>,
}

impl TextureUpload {
    /// Creates the texture `descriptor` describes, with `data` to fill it.
    ///
    /// `data` is mip levels one after another, largest first, and within each
    /// its layers or slices, with no padding between rows. That's wgpu's
    /// `MipMajor` order. A vector or a boxed slice moves in without a copy,
    /// and is freed as it's uploaded.
    ///
    /// How much data there is says how many levels it holds. The texture can
    /// have more, such as to generate the rest on the GPU, and the upload
    /// leaves those alone.
    ///
    /// The texture gets the `COPY_DST` usage whether or not it was asked for.
    /// A cubemap or an array of one layer needs the descriptor's
    /// `texture_binding_view_dimension` for [`ready_view`](Self::ready_view),
    /// since wgpu takes them for an array and a plain texture.
    ///
    /// # Errors
    ///
    /// Returns an error if the format can't be written from memory, or if
    /// `data` isn't exactly the texture's first level or more.
    pub fn new(
        device: &wgpu::Device,
        descriptor: &wgpu::TextureDescriptor<'_>,
        data: impl Into<Vec<u8>>,
    ) -> Result<Self, TextureUploadError> {
        let data = data.into();
        let layout = Layout::new(descriptor, data.len())?;
        Ok(Self::create(device, descriptor, layout, data, 0, None))
    }

    /// Creates the texture `descriptor` describes, with `data` for its
    /// smallest mip levels, and the rest to come from `later`, one at a time
    /// from the next one up.
    ///
    /// `data` is packed as it is for [`new`](Self::new), and has every level
    /// from its largest down. It can be the whole texture.
    ///
    /// # Errors
    ///
    /// Returns an error if the format can't be written from memory, or if
    /// `data` isn't exactly the texture's last level or more.
    pub fn with_later_levels(
        device: &wgpu::Device,
        descriptor: &wgpu::TextureDescriptor<'_>,
        data: impl Into<Vec<u8>>,
        later: LevelReceiver,
    ) -> Result<Self, TextureUploadError> {
        let data = data.into();
        let (layout, data_start) = Layout::ending_with(descriptor, data.len())?;
        Ok(Self::create(device, descriptor, layout, data, data_start, Some(later)))
    }

    /// Creates the texture, and its upload.
    fn create(
        device: &wgpu::Device,
        descriptor: &wgpu::TextureDescriptor<'_>,
        layout: Layout,
        data: Vec<u8>,
        data_start: usize,
        later: Option<LevelReceiver>,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            usage: descriptor.usage | wgpu::TextureUsages::COPY_DST,
            ..descriptor.clone()
        });
        Self { texture, view_dimension: descriptor.texture_binding_view_dimension, layout, data, data_start, later }
    }

    /// Uploads up to `max_bytes` more, and returns the texture once all of
    /// its data is there, or `None` while some is left.
    ///
    /// It writes at least a row, or a row of blocks in a compressed format,
    /// so it always gets there however small `max_bytes` is. `usize::MAX`
    /// uploads everything natively. On web a call never uploads more than
    /// 8 MiB, since Firefox can lose the device over a few times that in one
    /// frame, so call it only once a frame there. In Firefox, an upload blocks
    /// the page for about 0.7 ms a MiB, so 2 MiB a frame is a good start. For
    /// several textures at once, a [`TextureUploadQueue`] shares the budget
    /// between them.
    ///
    /// Calling it again once it's finished writes nothing, and gives the same
    /// texture. While a later level hasn't been loaded, it writes nothing and
    /// gives `None`, so never wait for one in a loop. If the load has stopped,
    /// that stays so, and [`is_stopped`](Self::is_stopped) tells.
    ///
    /// # Panics
    ///
    /// If a later level isn't its size.
    pub fn write_next(&mut self, queue: &wgpu::Queue, max_bytes: usize) -> Option<wgpu::Texture> {
        self.take_later();
        let max_bytes = MAX_CALL_BYTES.map_or(max_bytes, |most| max_bytes.min(most));
        let mut written = 0;
        loop {
            // The first write goes ahead even if a row is over the budget.
            let part = self.write_part(queue, max_bytes.saturating_sub(written), written == 0);
            if part == 0 {
                break;
            }
            written += part;
        }
        self.is_finished().then(|| self.texture.clone())
    }

    /// Makes one write of up to `max_bytes`, all in one mip level, and
    /// returns how many it wrote. That's none if there's no level to write, or
    /// if a row is more than `max_bytes`, unless it's `forced` to write one.
    fn write_part(&mut self, queue: &wgpu::Queue, max_bytes: usize, forced: bool) -> usize {
        if !self.has_data() {
            return 0;
        }
        let next = self.layout.next_write(self.left());
        let Some(write) = next.and_then(|write| write.within(max_bytes, forced)) else { return 0 };
        self.write(queue, &write);
        self.data.truncate(write.bytes.start - self.data_start);
        // Allocators do this in place, natively and on web, so nothing is
        // copied however much is left.
        self.data.shrink_to_fit();
        self.take_later();
        write.bytes.len()
    }

    /// Takes the next later level, if it's needed and has been loaded.
    fn take_later(&mut self) {
        if self.has_data() || self.data_start == 0 {
            return;
        }
        let Some(later) = &self.later else { return };
        match later.try_next() {
            Ok(Some(level)) => {
                let start = self.layout.level_before(self.data_start).expect("the data doesn't start at 0");
                assert_eq!(level.len(), self.data_start - start, "a later mip level is its own size");
                (self.data, self.data_start) = (level, start);
            }
            Ok(None) => {}
            Err(NoMoreLevels) => self.later = None,
        }
    }

    /// Returns whether there's anything to upload now.
    const fn has_data(&self) -> bool {
        !self.data.is_empty()
    }

    /// Returns how much of the texture isn't uploaded, loaded or not.
    const fn left(&self) -> usize {
        self.data_start + self.data.len()
    }

    /// Returns whether it has every level up to [`BASE_SIDE`], or if the
    /// smallest is larger, that one.
    fn has_base(&self) -> bool {
        self.is_finished() || (!self.ready_levels().is_empty() && self.next_level_side() > BASE_SIDE)
    }

    /// Returns the longer side in pixels of the level being uploaded.
    fn next_level_side(&self) -> u32 {
        self.layout.next_level_side(self.left())
    }

    /// Returns how many bytes are left of the level being uploaded.
    fn bytes_to_next_level(&self) -> usize {
        self.layout.bytes_to_next_level(self.left())
    }

    /// Returns whether all the data has been uploaded, later levels included.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.left() == 0
    }

    /// Returns whether it'll never finish, since its later levels' sender is
    /// gone, as [`write_next`](Self::write_next) last found it. What it has is
    /// all uploaded, and stays usable.
    #[must_use]
    pub const fn is_stopped(&self) -> bool {
        !self.is_finished() && !self.has_data() && self.later.is_none()
    }

    /// Returns how many bytes are in memory to be uploaded. That counts every
    /// later level that has been loaded, and none that hasn't.
    #[must_use]
    pub fn bytes_left(&self) -> usize {
        self.data.len() + self.later.as_ref().map_or(0, LevelReceiver::bytes_waiting)
    }

    /// Returns the texture, finished or not. Levels that haven't been
    /// uploaded read as zeros.
    #[must_use]
    pub const fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Returns the mip levels that are all there, which is empty until the
    /// smallest is. It grows downwards, to start at 0 once it's finished.
    #[must_use]
    pub fn ready_levels(&self) -> Range<u32> {
        self.layout.ready_levels(self.left())
    }

    /// Returns a view of the levels that are all there, bound as the
    /// descriptor's `texture_binding_view_dimension` says, or `None` until
    /// the smallest is.
    ///
    /// A view doesn't grow, so take another once
    /// [`ready_levels`](Self::ready_levels) has changed, and rebuild the bind
    /// group with it. For any other kind of view, make one of
    /// [`texture`](Self::texture) with those levels.
    #[must_use]
    pub fn ready_view(&self) -> Option<wgpu::TextureView> {
        self.ready_view_descriptor().map(|descriptor| self.texture.create_view(&descriptor))
    }

    /// Returns what to create [`ready_view`](Self::ready_view) with.
    fn ready_view_descriptor(&self) -> Option<wgpu::TextureViewDescriptor<'static>> {
        let levels = self.ready_levels();
        (!levels.is_empty()).then(|| wgpu::TextureViewDescriptor {
            dimension: self.view_dimension,
            base_mip_level: levels.start,
            mip_level_count: Some(levels.end - levels.start),
            ..wgpu::TextureViewDescriptor::default()
        })
    }

    /// Records one write of the data to the texture.
    fn write(&self, queue: &wgpu::Queue, write: &Write) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { mip_level: write.level, origin: write.origin, ..self.texture.as_image_copy() },
            &self.data[write.bytes.start - self.data_start..write.bytes.end - self.data_start],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(write.row_bytes),
                rows_per_image: Some(write.rows_per_image),
            },
            write.size,
        );
    }
}

/// Why a [`TextureUpload`] couldn't start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TextureUploadError {
    /// The format has no layout in memory to write from, such as some depth
    /// formats.
    #[error("a {0:?} texture can't be uploaded from memory")]
    Format(wgpu::TextureFormat),

    /// The data isn't the size of any number of the texture's smallest mip
    /// levels, where the rest come later.
    #[error(
        "there are {found} bytes, which isn't the size of any number of its {levels} mip levels, from the smallest"
    )]
    BaseLength {
        /// How many bytes were given.
        found: usize,

        /// How many levels the texture has.
        levels: u32,
    },

    /// The data isn't the size of any number of the texture's mip levels,
    /// counted from the largest.
    #[error(
        "there are {found} bytes, but the largest mip level takes {first_level} and all {levels} take {all_levels}"
    )]
    DataLength {
        /// How many bytes were given.
        found: usize,

        /// How many the largest level takes.
        first_level: u64,

        /// How many levels the texture has.
        levels: u32,

        /// How many bytes they take together.
        all_levels: u64,
    },
}

#[cfg(test)]
mod tests;
