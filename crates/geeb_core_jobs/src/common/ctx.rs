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

    /// Starts a sub-job as [`spawn`](Self::spawn) does, whose closure also
    /// returns something for this job, such as the receiving end of a channel
    /// that the sub-job sends to.
    ///
    /// The closure runs before this returns, as it does for `spawn`, and only
    /// its future runs as the sub-job.
    #[allow(clippy::missing_panics_doc, reason = "a spawn always calls its closure before it returns")]
    pub fn spawn_with<R, T, F>(&self, job: impl FnOnce(JobCtx<C>) -> (R, F)) -> (R, SubJobHandle<T>)
    where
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
    /// gives besides the job's future. Unlike a sub-job, it isn't cancelled
    /// with this job, so it can go on once this one is done.
    ///
    /// It runs until it's done, or the runner is dropped, which cancels it.
    /// Nothing else stops it, so it should stop by itself once it's of no
    /// use, such as when the other end of the channel that it returns is
    /// dropped.
    pub fn spawn_detached<R, F>(&self, job: impl FnOnce(JobCtx<C>) -> (R, F)) -> R
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (returned, handle) = self.spawn_with(job);
        handle.detach();
        returned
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
    fn a_spawns_closure_can_return_something_at_once() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), 5);
        // A borrow from here and an `Rc` show that it stays on this thread.
        let local = std::rc::Rc::new(1);
        let mut calls = 0;
        let ((returned, got), mut handle) = jobs.spawn_with(|ctx| {
            calls += 1;
            let (sender, got) = mpsc::channel();
            let job = async move {
                let (doubled, sub_job) = ctx.spawn_with(|ctx| (*ctx * 2, async move { *ctx + 1 }));
                let _ = sender.send(doubled);
                sub_job.await
            };
            ((std::rc::Rc::clone(&local), got), job)
        });
        assert_eq!((calls, std::rc::Rc::ptr_eq(&returned, &local)), (1, true));
        assert_eq!(got.recv_timeout(TIMEOUT), Ok(10));

        // The handle is one like any other.
        jobs.advance_tick();
        assert_eq!(wait_for(&mut handle, &jobs), 6);
    }

    #[test]
    fn a_detached_job_outlives_the_job_that_started_it() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), ());
        let (go, wait) = mpsc::channel::<()>();
        let mut handle = jobs.spawn(move |ctx| async move {
            ctx.spawn_detached(|_| {
                let (sender, got) = mpsc::channel();
                let job = async move {
                    let _ = wait.recv();
                    let _ = sender.send(7);
                };
                (got, job)
            })
        });
        jobs.advance_tick();
        let got = wait_for(&mut handle, &jobs);
        drop(handle);
        let _ = go.send(());
        assert_eq!(got.recv_timeout(TIMEOUT), Ok(7));
    }

    #[test]
    fn dropping_the_runner_cancels_its_detached_jobs() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, dropped) = mpsc::channel();
        let (started, has_started) = mpsc::channel();
        let sub_sender = sender.clone();
        jobs.spawn_detached(|ctx| {
            let signal = DropSignal(sender);
            let job = async move {
                let _signal = signal;
                let sub_signal = DropSignal(sub_sender);
                ctx.spawn_detached(|ctx| {
                    let job = async move {
                        let _held = (sub_signal, ctx);
                        std::future::pending::<()>().await;
                    };
                    ((), job)
                });
                let _ = started.send(());
                std::future::pending::<()>().await;
                // Each job holds its context, which mustn't keep the runner.
                drop(ctx);
            };
            ((), job)
        });
        has_started.recv_timeout(TIMEOUT).expect("it starts");
        assert!(dropped.try_recv().is_err(), "nothing else stops them");
        drop(jobs);
        for _ in 0..2 {
            dropped.recv_timeout(TIMEOUT).expect("both are dropped with the runner");
        }
    }

    #[test]
    fn a_detached_jobs_panic_is_raised() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        jobs.spawn_detached(|_| ((), async { panic!("detached") }));
        let payload = raised_panic_within_timeout(&jobs);
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"detached"));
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
