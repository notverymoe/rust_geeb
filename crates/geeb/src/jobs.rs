//! The cart's jobs: async work, such as loading, that runs while the cart
//! carries on.
//!
//! - [`CartCtx::spawn`](crate::CartCtx::spawn) gives a handle to the job's
//!   result, which shows from the tick after the spawn.
//! - [`CartCtx::spawn_with`](crate::CartCtx::spawn_with) also returns something
//!   at once, such as a stream the job fills as it goes.
//! - [`CartCtx::spawn_detached`](crate::CartCtx::spawn_detached) returns only
//!   that, for a job with no result or handle, which runs until it's done or
//!   GEEB exits.

use geeb_core_files::{Files, WeakFiles};

pub use geeb_core_jobs::{
    JobHandle, JobSet, JobsSettings, RecvError, SubJobHandle, SubJobSet, Tick, join_all, yield_if_due,
};

/// What a job is given when it starts. It derefs to [`JobContext`], so a job
/// reaches the cart's files with `ctx.files()`, as a callback does.
pub type JobCtx = geeb_core_jobs::JobCtx<JobContext>;

/// The runtime's jobs, with the context it lends them.
pub(crate) type CartJobs = geeb_core_jobs::Jobs<JobContext>;

/// What GEEB lends every job, through its [`JobCtx`].
///
/// It holds the cart's files weakly, so a job never keeps them open past the
/// runtime: at exit, natively, the files still finish the writes already
/// queued before their I/O thread stops.
#[derive(Debug, Clone)]
pub struct JobContext {
    /// The cart's files, owned by the runtime.
    files: WeakFiles,
}

impl JobContext {
    /// Returns a context lending jobs `files`.
    pub(crate) fn new(files: &Files) -> Self {
        Self { files: files.downgrade() }
    }

    /// Returns the cart's files.
    ///
    /// Start reads and writes with them, then let them go: the futures own
    /// what they need, while holding the files across an `.await` keeps them
    /// open past the runtime.
    ///
    /// # Panics
    ///
    /// Once the runtime has dropped the files, which only happens while GEEB
    /// exits; the panic then stops the job at once. A job writing something
    /// that matters, such as a save, should use
    /// [`try_files`](Self::try_files) instead.
    #[must_use]
    pub fn files(&self) -> Files {
        self.try_files().expect("the cart's files are gone: GEEB is exiting")
    }

    /// Returns the cart's files, or `None` once the runtime has dropped them,
    /// while GEEB exits.
    #[must_use]
    pub fn try_files(&self) -> Option<Files> {
        self.files.upgrade()
    }
}
