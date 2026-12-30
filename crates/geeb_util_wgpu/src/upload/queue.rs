//! Sharing a budget between many uploads: [`TextureUploadQueue`].

use std::{cmp::Reverse, ops::Range, time::Duration};

use super::{MAX_CALL_BYTES, TextureUpload};

const MIB: u64 = 1024 * 1024;

/// The longest side, in pixels, of a mip level that every texture gets before
/// any gets a larger one. It's enough to pass for the texture until the rest
/// arrives, for a sixteenth of the bytes of one of 2048².
pub const BASE_SIDE: u32 = 512;

/// How fast a [`TextureUploadQueue`] uploads.
///
/// A frame's budget is the rate times how long the frame took, so uploads
/// take the same share of the time at any refresh rate. That time is the
/// thread's own, since the call copies the data to where the GPU can read it,
/// which on some GPUs is across the bus already.
///
/// Behind a loading screen it can go a lot faster. Natively nothing limits
/// it, but on web a frame never uploads more than 8 MiB, since Firefox can
/// lose the device over a few times that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadRate {
    /// How many bytes to upload a second.
    pub bytes_per_second: u64,

    /// How many bytes a write counts as, on top of its own. Each has a cost
    /// of its own, whatever its size, which is nearly all of a small mip
    /// level's.
    pub write_overhead: u32,

    /// The longest frame to make up for. A longer one gets this one's budget,
    /// so a hitch isn't followed by a large upload.
    pub max_dt: Duration,
}

impl UploadRate {
    /// Returns how many bytes a frame that took `dt` can upload. `remainder`
    /// is the part of a byte left over, in billionths, which goes from each
    /// frame to the next so that a low rate doesn't round down to nothing.
    fn budget(self, dt: Duration, remainder: &mut u128) -> u64 {
        const BILLION: u128 = 1_000_000_000;
        let billionths = u128::from(self.bytes_per_second) * dt.min(self.max_dt).as_nanos() + *remainder;
        *remainder = billionths % BILLION;
        u64::try_from(billionths / BILLION).unwrap_or(u64::MAX)
    }
}

/// 480 MiB a second natively and 120 on web, which are 8 and 2 MiB a frame at
/// 60 Hz. That's about 5% of the thread's time natively, and 8% in Firefox.
impl Default for UploadRate {
    fn default() -> Self {
        // A write costs about 11 µs natively and in Firefox, where a MiB
        // costs 0.09 and 0.7 ms.
        let (mib, write_overhead) =
            if cfg!(all(target_family = "wasm", target_os = "unknown")) { (120, 16 * 1024) } else { (480, 128 * 1024) };
        Self { bytes_per_second: mib * MIB, write_overhead, max_dt: Duration::from_millis(34) }
    }
}

/// Uploads many textures over several frames, sharing one budget.
///
/// It goes in two stages:
///
/// 1. **Every texture gets its levels up to 512 pixels a side.** Whichever is
///    closest to its next level goes first, so they all start as a blur and
///    sharpen together. A texture whose smallest level is larger than that
///    gets it here too, since it has nothing to show without it.
/// 2. **Then the larger levels,** by priority, then whichever is closest.
///
/// One that's pushed later still gets the first stage before any other goes on
/// with the second. Each is pushed with a key of the caller's choosing, which
/// comes back with every view of it:
///
/// ```ignore
/// uploads.push(material, 0, load.into_upload(ctx.device(), "wall")?);
///
/// // Once a frame:
/// for ready in uploads.write_next(ctx.queue(), dt) {
///     self.materials[ready.key].set_view(ctx.device(), ready.view);
/// }
/// ```
///
/// What's waiting stays in memory, so a cart with a lot to load can look at
/// [`bytes_left`](Self::bytes_left) before it starts on more.
#[derive(Debug)]
pub struct TextureUploadQueue<K> {
    rate: UploadRate,

    /// The uploads, in the order they were pushed.
    entries: Vec<Entry<K>>,

    /// How far the last frames went over their budgets, which the next ones
    /// make up for.
    debt: u64,

    /// What the last frame had left that was too little for a row, which the
    /// next one gets.
    unspent: u64,

    /// The part of a byte the last budget left over, in billionths.
    remainder: u128,
}

/// An upload in the queue.
#[derive(Debug)]
struct Entry<K> {
    key: K,
    priority: i32,
    upload: TextureUpload,

    /// The levels it had when it was last given out.
    given: Range<u32>,
}

impl<K> Entry<K> {
    /// Returns when it's next to be uploaded, the least first.
    fn turn(&self) -> impl Ord + use<K> {
        let is_past_base = self.upload.has_base();
        let (priority, bytes) = (Reverse(self.priority), self.upload.bytes_to_next_level());
        (is_past_base, is_past_base.then_some(priority), bytes, priority)
    }
}

/// A texture with more of its mip levels there than before, from
/// [`TextureUploadQueue::write_next`].
#[derive(Debug, Clone)]
pub struct ReadyTexture<K> {
    /// The key it was pushed with.
    pub key: K,

    /// The texture, whose other levels read as zeros until they're there.
    pub texture: wgpu::Texture,

    /// A view of the levels that are there, to bind in place of the last one.
    pub view: wgpu::TextureView,

    /// Which levels those are.
    pub levels: Range<u32>,

    /// Whether that's everything, and the last there is of this texture.
    pub is_finished: bool,
}

impl<K: Clone> TextureUploadQueue<K> {
    /// Creates an empty queue.
    #[must_use]
    pub const fn new(rate: UploadRate) -> Self {
        Self { rate, entries: Vec::new(), debt: 0, unspent: 0, remainder: 0 }
    }

    /// Changes how fast it uploads, from the next call on.
    pub const fn set_rate(&mut self, rate: UploadRate) {
        self.rate = rate;
    }

    /// Adds an upload. The one with the highest `priority` gets its levels
    /// over 512 pixels first, such as by how large it is on the screen. Until
    /// then it only settles ties, as does the order they were pushed in.
    pub fn push(&mut self, key: K, priority: i32, upload: TextureUpload) {
        self.entries.push(Entry { key, priority, upload, given: 0..0 });
    }

    /// Uploads as much as a frame that took `dt` can, and returns each
    /// texture that has a new mip level, once, with a view of all it has.
    /// Finished ones leave the queue.
    ///
    /// Those with later levels to come stay while they load. If a load stops
    /// early, its texture leaves without being given as finished, and keeps
    /// what it has.
    ///
    /// Call it once a frame. However low the rate, it always gets there: a
    /// frame can go over by one small write, and the next ones make up for
    /// it.
    ///
    /// # Panics
    ///
    /// If a later level isn't its size, as for [`TextureUpload::write_next`].
    pub fn write_next(&mut self, queue: &wgpu::Queue, dt: Duration) -> Vec<ReadyTexture<K>> {
        let budget = self.rate.budget(dt, &mut self.remainder).saturating_add(self.unspent);
        let budget = MAX_CALL_BYTES.map_or(budget, |most| budget.min(most as u64));
        let available = budget.saturating_sub(self.debt);
        self.debt = self.debt.saturating_sub(budget);
        self.unspent = 0;
        for entry in &mut self.entries {
            entry.upload.take_later();
        }

        let overhead = u64::from(self.rate.write_overhead);
        let mut spent = 0_u64;
        while spent < available {
            let waiting = self.entries.iter_mut().filter(|entry| entry.upload.has_data());
            let next = waiting.min_by_key(|entry| entry.turn());
            let Some(entry) = next else { break };
            let is_first = spent == 0;
            let mut room = (available - spent).saturating_sub(overhead);
            if is_first {
                // Otherwise a rate too low to cover the overhead each frame
                // would pay it for every row.
                room = room.max(overhead);
            }
            let written = entry.upload.write_part(queue, usize::try_from(room).unwrap_or(usize::MAX), is_first);
            if written == 0 {
                // Less than a row and its overhead, so it can't build up.
                self.unspent = available - spent;
                break;
            }
            spent += written as u64 + overhead;
        }
        self.debt += spent.saturating_sub(available);
        self.take_ready()
    }

    /// Returns the textures with levels that haven't been given out, and
    /// drops those that are finished or never will be.
    fn take_ready(&mut self) -> Vec<ReadyTexture<K>> {
        let mut ready = Vec::new();
        self.entries.retain_mut(|entry| {
            let (levels, is_finished) = (entry.upload.ready_levels(), entry.upload.is_finished());
            if levels != entry.given
                && let Some(view) = entry.upload.ready_view()
            {
                entry.given = levels.clone();
                let (key, texture) = (entry.key.clone(), entry.upload.texture().clone());
                ready.push(ReadyTexture { key, texture, view, levels, is_finished });
            }
            !is_finished && !entry.upload.is_stopped()
        });
        ready
    }

    /// Drops the uploads whose key `keep` returns `false` for, such as those
    /// of a level that's been left.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.entries.retain(|entry| keep(&entry.key));
    }

    /// Returns how many bytes are in memory to be uploaded, with every later
    /// level that has been loaded.
    #[must_use]
    pub fn bytes_left(&self) -> usize {
        self.entries.iter().map(|entry| entry.upload.bytes_left()).sum()
    }

    /// Returns whether every texture that was pushed has its levels up to
    /// [`BASE_SIDE`], or all it has if it's smaller, such as to end a loading
    /// screen on. Textures that are still loading haven't been pushed.
    #[must_use]
    pub fn has_bases(&self) -> bool {
        self.entries.iter().all(|entry| entry.upload.has_base())
    }

    /// Returns how many textures aren't finished, those that wait for their
    /// larger levels included.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether there's nothing left, neither to upload nor still
    /// loading.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod tests;
