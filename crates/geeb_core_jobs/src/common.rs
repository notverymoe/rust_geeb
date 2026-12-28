//! What both runners share: the public types carts and the runtime use, the
//! handles, and the slice that `yield_if_due` reads.

pub(crate) mod backend;
pub(crate) mod ctx;
pub(crate) mod deadline;
pub(crate) mod handle_inner;
pub(crate) mod handle_job;
pub(crate) mod handle_sub_job;
pub(crate) mod set;

#[cfg(test)]
pub(crate) mod testing;

use web_time::Duration;

pub use backend::Jobs;
pub use ctx::JobCtx;
pub use deadline::yield_if_due;
pub use handle_job::JobHandle;
pub use handle_sub_job::{SubJobHandle, join_all};
pub use set::{JobSet, SubJobSet};

pub(crate) use handle_inner::{JobHandleInner, take_finished};

/// Why [`JobHandle::try_recv`] gave no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecvError {
    /// The result was already taken.
    Empty,

    /// The job hasn't finished, or it has but this is still the tick it was
    /// spawned in.
    NotReady,

    /// The job was cancelled before it finished, such as by its runner being
    /// dropped. The handle is empty from then on.
    Cancelled,
}

/// How jobs run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsSettings {
    /// Native: how many worker threads run jobs. At least one is started.
    /// Ignored on web, where jobs run on the main thread.
    pub workers: usize,

    /// Web: the least time jobs get each frame while the page is visible,
    /// however full the cart's frames are, until changed at runtime. Where
    /// there's room, they get three quarters of the frame, less what the cart
    /// takes, and then the browser's idle time. Ignored natively, where
    /// workers run jobs beside the main thread.
    pub min_budget: Duration,
}

impl Default for JobsSettings {
    /// A worker for every core but one, which is left to the main thread, and
    /// at least 2 ms a frame on web.
    fn default() -> Self {
        Self {
            workers: std::thread::available_parallelism().map_or(1, |cores| cores.get().saturating_sub(1).max(1)),
            min_budget: Duration::from_millis(2),
        }
    }
}

/// A tick of the cart's loop, which times when a job's result may show.
///
/// It's `Copy` and ordered, and only GEEB makes one, so a cart can keep it
/// as a compact key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tick(u64);

impl Tick {
    /// Returns the first tick, which a runner starts from.
    pub(crate) const fn new() -> Self {
        Self(0)
    }

    /// Returns the tick after this one.
    pub(crate) const fn next(self) -> Self {
        Self(self.0 + 1)
    }
}
