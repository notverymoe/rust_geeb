//! [`JobCtx`], what each job is given: its sub-jobs and the runtime's
//! context.

use crate::{JobHandle, SubJobHandle};

/// What a job is given when it starts: the runner's means of working inside
/// the job, and a clone of its context, which it derefs to, so a job reaches
/// the context's methods directly.
pub struct JobCtx<C: Clone> {
    /// The runner's side, for the work the job does inside itself.
    backend: JobsBackendCtx,

    /// The context the runtime lends jobs.
    context: C,
}

impl<C: Clone> std::ops::Deref for JobCtx<C> {
    type Target = C;

    fn deref(&self) -> &C {
        &self.context
    }
}

impl<C: Clone> JobCtx<C> {
    /// Starts a sub-job on the same runner: `job` is given its own
    /// [`JobCtx`], with a clone of the context. Await the returned handle for
    /// its result, which comes as soon as it finishes. Sub-jobs run alongside
    /// the job, in parallel natively, so spawning several and then awaiting
    /// them overlaps their work. Dropping the handle cancels the sub-job.
    pub fn spawn<T, F>(&self, job: impl FnOnce(JobCtx<C>) -> F) -> SubJobHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let context = self.context.clone();
        SubJobHandle::new(self.backend.do_spawn(move |backend| job(JobCtx::new(backend, context))))
    }

    /// Takes over a job the cart spawned, whose handle was moved into this
    /// job, so it can be awaited like a sub-job: with no tick delay, and
    /// cancelled if the returned handle is dropped. Only a job can do this,
    /// since the cart's callbacks can't wait.
    ///
    /// # Panics
    ///
    /// If the handle is already empty, its result taken or its cancellation
    /// reported, which is always a bug.
    #[allow(clippy::unused_self, reason = "taking the context keeps this to code running inside a job")]
    pub fn adopt<T>(&self, handle: JobHandle<T>) -> SubJobHandle<T> {
        match handle {
            JobHandle::Waiting(inner) => SubJobHandle::new(inner.task),
            JobHandle::Finished => panic!("adopted a job handle that was already emptied"),
        }
    }
}

impl<C: Clone> JobCtx<C> {
    /// Returns a job's context, from the runner's side of it and a clone of
    /// the runtime's context.
    pub(crate) const fn new(backend: JobsBackendCtx, context: C) -> Self {
        Self { backend, context }
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use crate::native::backend::JobNativeCtx as JobsBackendCtx;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use crate::web::backend::JobWebCtx as JobsBackendCtx;

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };

    use crate::{
        Jobs, JobsSettings,
        common::testing::{DropSignal, TIMEOUT, raised_panic_within_timeout, wait_for},
    };

    use super::*;

    #[test]
    fn a_sub_job_gives_its_result_to_its_job_with_no_tick_delay() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, got) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            let value = ctx.spawn(|_| async { 7 }).await;
            let _ = sender.send(value);
        });

        // The tick never advances, so only the cart's handle waits for one.
        assert_eq!(got.recv_timeout(TIMEOUT), Ok(7));
    }

    #[test]
    fn a_sub_job_gets_a_clone_of_the_context() {
        let context = Arc::new(AtomicUsize::new(0));
        let mut jobs = Jobs::new("test", JobsSettings::default(), Arc::clone(&context));
        let mut handle = jobs.spawn(|ctx| async move {
            ctx.spawn(|sub_ctx| async move { sub_ctx.fetch_add(1, Ordering::Relaxed) }).await
        });

        jobs.advance_tick();
        wait_for(&mut handle, &jobs);
        assert_eq!(context.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn dropping_a_jobs_handle_cancels_its_sub_jobs() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, dropped) = mpsc::channel();
        let (spawned, has_spawned) = mpsc::channel();
        let handle = jobs.spawn(move |ctx| async move {
            let signal = DropSignal(sender);
            let sub_job = ctx.spawn(move |_| async move {
                let _signal = signal;
                std::future::pending::<()>().await;
            });
            let _ = spawned.send(());
            sub_job.await;
        });
        has_spawned.recv_timeout(TIMEOUT).expect("the job spawns its sub-job");

        // The sub-job is pending forever, so only cancellation drops it.
        drop(handle);
        dropped.recv_timeout(TIMEOUT).expect("the sub-job is dropped with its job");
    }

    #[test]
    fn a_job_awaits_an_adopted_cart_handle_with_no_tick_delay() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let first = jobs.spawn(|_| async { 5 });
        let (sender, got) = mpsc::channel();
        let _second = jobs.spawn(move |ctx| async move {
            let value = ctx.adopt(first).await;
            let _ = sender.send(value + 1);
        });

        // Still the tick both were spawned in.
        assert_eq!(got.recv_timeout(TIMEOUT), Ok(6));
    }

    #[test]
    fn adopting_an_emptied_handle_panics() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let _handle = jobs.spawn(|ctx| async move {
            ctx.adopt(JobHandle::<u32>::Finished).await;
        });
        let payload = raised_panic_within_timeout(&jobs);
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"adopted a job handle that was already emptied"));
    }

    #[test]
    fn a_sub_jobs_panic_is_raised_like_any_jobs() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let _handle = jobs.spawn(|ctx| async move {
            ctx.spawn(|_| async { panic!("sub-job boom") }).await;
        });
        let payload = raised_panic_within_timeout(&jobs);
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"sub-job boom"));
    }
}
