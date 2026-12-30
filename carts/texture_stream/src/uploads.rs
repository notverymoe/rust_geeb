//! The three ways of uploading the same textures.

use std::collections::VecDeque;

use geeb::{time::Duration, wgpu};
use geeb_util_wgpu::{ReadyTexture, TextureUpload, TextureUploadQueue, UploadRate};

use crate::pattern::COUNT;

/// A way to upload the textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// A [`TextureUploadQueue`], which gives every texture its small mip levels first.
    Queue,

    /// One texture after another, each until it's finished, at the same rate.
    InTurn,

    /// As much in a frame as the queue allows, which natively is all of it.
    AtOnce,
}

impl Way {
    pub(crate) const ALL: [Self; 3] = [Self::Queue, Self::InTurn, Self::AtOnce];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::InTurn => "in turn",
            Self::AtOnce => "at once",
        }
    }
}

/// The uploads of a run. Each texture's key is its cell.
pub(crate) enum Uploads {
    Queue(TextureUploadQueue<usize>),
    InTurn { rate: UploadRate, left: VecDeque<(usize, TextureUpload)> },
}

impl Uploads {
    pub(crate) fn new(way: Way, rate: UploadRate) -> Self {
        match way {
            Way::Queue => Self::Queue(TextureUploadQueue::new(rate)),
            Way::InTurn => Self::InTurn { rate, left: VecDeque::with_capacity(COUNT) },
            Way::AtOnce => {
                let rate = UploadRate { bytes_per_second: u64::MAX, ..rate };
                Self::Queue(TextureUploadQueue::new(rate))
            }
        }
    }

    pub(crate) fn push(&mut self, index: usize, upload: TextureUpload) {
        match self {
            Self::Queue(queue) => queue.push(index, 0, upload),
            Self::InTurn { left, .. } => left.push_back((index, upload)),
        }
    }

    /// Uploads a frame's worth, and returns the textures with a new level.
    pub(crate) fn write_next(&mut self, queue: &wgpu::Queue, dt: Duration) -> Vec<ReadyTexture<usize>> {
        let (rate, left) = match self {
            Self::Queue(uploads) => return uploads.write_next(queue, dt),
            Self::InTurn { rate, left } => (*rate, left),
        };
        let mut bytes = (rate.bytes_per_second as f64 * dt.min(rate.max_dt).as_secs_f64()) as usize;
        if cfg!(target_arch = "wasm32") {
            // What the queue keeps to, since this makes several calls a frame.
            bytes = bytes.min(8 << 20);
        }
        let mut ready = Vec::new();
        while bytes > 0
            && let Some((index, upload)) = left.front_mut()
        {
            let (levels, before) = (upload.ready_levels(), upload.bytes_left());
            upload.write_next(queue, bytes);
            bytes = bytes.saturating_sub(before - upload.bytes_left());
            let (key, is_finished) = (*index, upload.is_finished());
            if upload.ready_levels() != levels
                && let Some(view) = upload.ready_view()
            {
                let (texture, levels) = (upload.texture().clone(), upload.ready_levels());
                ready.push(ReadyTexture { key, texture, view, levels, is_finished });
            }
            if !is_finished {
                break;
            }
            left.pop_front();
        }
        ready
    }

    pub(crate) fn bytes_left(&self) -> usize {
        match self {
            Self::Queue(queue) => queue.bytes_left(),
            Self::InTurn { left, .. } => left.iter().map(|(_, upload)| upload.bytes_left()).sum(),
        }
    }
}
