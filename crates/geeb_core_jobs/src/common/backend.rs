//! [`Jobs`], the runner the runtime holds, over the runner for the target
//! being compiled.

use web_time::Duration;

/// The jobs runner, held by the runtime: it mints the [`Tick`] and runs
/// every job spawned through it.
///
/// `C` is the context every job reaches through its [`JobCtx`], cloned into
/// each: whatever the runtime lends jobs, such as the files. This crate
/// never looks inside it, so it depends on no other GEEB crate.
///
/// Dropping it stops the native workers after their current poll, without
/// waiting for them, and cancels the jobs queued on web.
#[derive(Debug)]
pub struct Jobs<C> {
    /// The runner for the target being compiled.
    backend: Backend,

    /// The context each job is given a clone of.
    context: C,
}

#[allow(clippy::missing_const_for_fn, reason = "wrapping type, underlying types differ on const")]
impl<C> Jobs<C> {
    /// Starts the runner, with the context its jobs are given. Natively,
    /// `name` prefixes the worker threads' names; Linux keeps 15 bytes of a
    /// thread's name, so keep it short.
    #[must_use]
    pub fn new(name: &str, settings: JobsSettings, context: C) -> Self {
        Self { backend: Backend::new(name, settings), context }
    }

    /// Advances the tick. The runtime calls it before every tick, the
    /// fallback tick included, and not on redraws that only draw.
    pub fn advance_tick(&mut self) {
        self.backend.advance_tick();
    }

    /// Starts a frame. The runtime calls it on every redraw, those that only
    /// draw included, before the cart does anything in it. On web, it
    /// refills the frame's minimum budget, and waiting work is drained once
    /// the cart is done; natively it does nothing.
    pub fn frame_started(&self) {
        self.backend.frame_started();
    }

    /// Sets the least time jobs get each frame on web while the page is
    /// visible, from the current frame on. Natively it does nothing.
    pub fn set_min_budget(&self, budget: Duration) {
        self.backend.set_min_budget(budget);
    }

    /// Raises a job's panic on this thread, if one is waiting. The runtime
    /// calls it at every callback boundary, so a job's panic ends the run
    /// whether or not anything polls its handle. On web a panic aborts where
    /// it happens, so this does nothing.
    pub fn raise_pending_panic(&self) {
        self.backend.raise_pending_panic();
    }

    /// Returns the current tick, which handles compare against their spawn
    /// tick.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.backend.tick()
    }

    /// Starts a job: `job` is given a [`JobCtx`], holding a clone of the
    /// context, and returns the job's future. The returned handle shows the
    /// result from the tick after this one, and dropping it cancels the job.
    pub fn spawn<T, F>(&self, job: impl FnOnce(JobCtx<C>) -> F) -> JobHandle<T>
    where
        C: Clone + Send + Sync + 'static,
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let context = self.context.clone();
        JobHandle::Waiting(self.backend.do_spawn(move |backend| job(JobCtx::new(backend, context))))
    }

    /// Starts a job as [`spawn`](Self::spawn) does, whose closure also returns
    /// something for the caller, such as the receiving end of a channel that
    /// the job sends to.
    ///
    /// The closure runs on this thread before this returns, as it does for
    /// `spawn`, and only its future runs as the job.
    #[allow(clippy::missing_panics_doc, reason = "a spawn always calls its closure before it returns")]
    pub fn spawn_with<R, T, F>(&self, job: impl FnOnce(JobCtx<C>) -> (R, F)) -> (R, JobHandle<T>)
    where
        C: Clone + Send + Sync + 'static,
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let mut returned = None;
        let handle = self.spawn(|ctx| {
            let (value, future) = job(ctx);
            returned = Some(value);
            future
        });
        (returned.expect("a spawn calls its closure before it returns"), handle)
    }

    /// Starts a job that nobody has a handle to, and returns what its closure
    /// gives besides the job's future.
    ///
    /// It runs until it's done, or this is dropped, which cancels it.
    pub fn spawn_detached<R, F>(&self, job: impl FnOnce(JobCtx<C>) -> (R, F)) -> R
    where
        C: Clone + Send + Sync + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let (returned, handle) = self.spawn_with(job);
        handle.detach();
        returned
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use crate::native::backend::JobsNativeBackend as Backend;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use crate::web::backend::JobsWebBackend as Backend;

use crate::{JobCtx, JobHandle, JobsSettings, Tick};

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };

    use super::*;
    use crate::{
        RecvError,
        common::testing::{TIMEOUT, wait_for},
    };

    #[test]
    fn advancing_moves_the_tick_forward() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), ());
        let before = jobs.tick();
        jobs.advance_tick();
        assert!(jobs.tick() > before);
    }

    #[test]
    fn a_spawned_jobs_result_shows_from_the_next_tick() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, ran) = mpsc::channel();
        let mut handle = jobs.spawn(move |_| async move {
            let _ = sender.send(());
            7
        });
        ran.recv_timeout(TIMEOUT).expect("the job runs");

        // However long it has been finished, the spawn tick never sees it.
        for _ in 0..10 {
            assert!(matches!(handle.try_recv(jobs.tick()), Err(RecvError::NotReady)));
            std::thread::sleep(Duration::from_millis(1));
        }

        jobs.advance_tick();
        assert_eq!(wait_for(&mut handle, &jobs), 7);
    }

    #[test]
    fn every_job_reaches_the_context_through_its_ctx() {
        let context = Arc::new(AtomicUsize::new(0));
        let mut jobs = Jobs::new("test", JobsSettings::default(), Arc::clone(&context));
        let mut handles: Vec<_> =
            (0..8).map(|_| jobs.spawn(|ctx| async move { ctx.fetch_add(1, Ordering::Relaxed) })).collect();

        jobs.advance_tick();
        for handle in &mut handles {
            wait_for(handle, &jobs);
        }
        assert_eq!(context.load(Ordering::Relaxed), 8);
    }
}
