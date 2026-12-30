//! The job that loads a file, and what each part of it took.

use std::{
    future::poll_fn,
    pin::pin,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use geeb::{
    CartCtx,
    jobs::JobHandle,
    time::{Duration, Instant},
};
use geeb_textures::{
    CompressedLoadDescriptor, CompressionSupport, ImageSource, Limits, TextureLoad, TextureLoadDescriptor,
};

use crate::cases::{Case, Request};

/// A loaded texture, still on the CPU, with what it took.
pub(crate) struct Loaded {
    pub(crate) texture: TextureLoad,

    /// How large the file is.
    pub(crate) file_bytes: usize,

    /// Reading the file, over the network on web.
    pub(crate) read: Phase,

    /// Decoding or transcoding it, and on web, copying it out of the browser if that decoded it.
    pub(crate) decode: Phase,
}

/// What one part of a load took.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Phase {
    /// From its start to its end, with whatever ran in between.
    pub(crate) elapsed: Duration,

    /// The time spent in its polls, which on web is taken from the page's thread.
    pub(crate) busy: Duration,

    /// The longest single poll. A job gets a slice of up to 2 ms for each on web, and gives way at the first yield after
    /// that, so the longest step between two yields is at most this and at least 2 ms less.
    pub(crate) longest_poll: Duration,
}

/// How far a job has got, which can be read after its handle is dropped.
#[derive(Default)]
pub(crate) struct Progress {
    is_decoding: AtomicBool,
    gone_at: Mutex<Option<Instant>>,
}

impl Progress {
    /// Returns whether the file has been read, so its decoding has started.
    pub(crate) fn is_decoding(&self) -> bool {
        self.is_decoding.load(Ordering::Acquire)
    }

    /// Returns when the job went, if it has, whether it finished or was cancelled.
    pub(crate) fn gone_at(&self) -> Option<Instant> {
        *self.gone_at.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Notes when the job that holds it goes.
struct Live(Arc<Progress>);

impl Drop for Live {
    fn drop(&mut self) {
        *self.0.gone_at.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }
}

/// Starts a job that loads `case`'s file, and says in `progress` how far it has got.
pub(crate) fn start(ctx: &CartCtx<'_>, case: Case, progress: &Arc<Progress>) -> JobHandle<Result<Loaded, String>> {
    let limits = Limits::from(ctx.device());
    let live = Live(Arc::clone(progress));
    ctx.spawn(move |job| async move {
        let live = live;
        let file = job.files().read_bytes(format!("/data/{}", case.file));
        let (file, read) = measure(file).await;
        let file = file.map_err(|error| error.to_string())?;
        live.0.is_decoding.store(true, Ordering::Release);

        let source = ImageSource::Bytes(&file);
        let (texture, decode) = match case.request {
            Request::Pixels { target, format, in_browser } => {
                let descriptor =
                    TextureLoadDescriptor::new(limits, target, format, [source]).with_browser_decoding(in_browser);
                measure(Box::pin(geeb_textures::load(None, descriptor))).await
            }
            Request::Compressed { target, format, without_bc } => {
                let mut limits = limits;
                if without_bc {
                    limits.compressed_formats = CompressionSupport::ETC2 | CompressionSupport::ASTC;
                }
                let descriptor = CompressedLoadDescriptor::new(limits, target, format, source);
                measure(Box::pin(geeb_textures::load_compressed(None, descriptor))).await
            }
        };
        let texture = texture.map_err(|error| error.to_string())?;

        Ok(Loaded { texture, file_bytes: file.len(), read, decode })
    })
}

/// Runs a future to its end, and returns what it took.
async fn measure<T>(future: impl Future<Output = T>) -> (T, Phase) {
    let mut future = pin!(future);
    let started_at = Instant::now();
    let mut phase = Phase::default();
    let output = poll_fn(|context| {
        let polled_at = Instant::now();
        let poll = future.as_mut().poll(context);
        let took = polled_at.elapsed();
        phase.busy += took;
        phase.longest_poll = phase.longest_poll.max(took);
        poll
    })
    .await;
    phase.elapsed = started_at.elapsed();
    (output, phase)
}
