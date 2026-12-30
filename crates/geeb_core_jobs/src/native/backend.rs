//! The native runner: jobs run on worker threads, one executor shared by
//! them all, beside the main thread.

use std::{
    any::Any,
    future::pending,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

use async_executor::Executor;
use async_task::{Runnable, Task};
use futures_lite::future::block_on;

use crate::{
    JobsSettings, Tick,
    common::{JobHandleInner, deadline::update_task_deadline},
};

/// How long a job runs before [`yield_if_due`](crate::yield_if_due)
/// gives way. There's no frame to protect natively: it bounds how long a
/// cancelled job keeps running, and how long other jobs on its worker
/// wait. The same as on web, so jobs behave alike.
const SLICE: Duration = Duration::from_millis(2);

/// What the workers, every job and the runtime share.
#[derive(Debug)]
struct Shared {
    /// The executor every worker runs, and every job is spawned onto.
    executor: Executor<'static>,

    /// The first job panic not yet raised on the main thread.
    panic: Mutex<Option<Box<dyn Any + Send>>>,

    /// Set when `panic` holds a payload, so the runtime's check is one load.
    panicked: AtomicBool,
}

impl Shared {
    /// Keeps a job's panic for the runtime to raise. Only the first is kept:
    /// the panic hook has already logged any later ones.
    fn raise(&self, payload: Box<dyn Any + Send>) {
        self.panic.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(payload);
        self.panicked.store(true, Ordering::Release);
    }
}

/// Spawns `job` onto `shared`'s executor, giving it a context for spawning
/// sub-jobs of its own, and returns its task. The cart's jobs and their
/// sub-jobs both start here.
fn spawn_task<T, F>(shared: &Arc<Shared>, job: impl FnOnce(JobNativeCtx) -> F) -> Task<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let future = job(JobNativeCtx { shared: Arc::downgrade(shared) });

    // Starts a fresh slice before every poll of the job, for
    // `yield_if_due` to read. Pinned inside this future, so nothing is
    // allocated.
    let future = async move {
        let mut job = std::pin::pin!(future);
        std::future::poll_fn(|cx| {
            update_task_deadline(SLICE, None);
            job.as_mut().poll(cx)
        })
        .await
    };

    let raiser = Arc::downgrade(shared);
    let future = async move {
        // Safe Unwind: nothing uses the job's state after the catch,
        // since the run ends at the runtime's next check. Bound before the
        // match, so the panicked future is dropped here rather than held
        // through the wait below.
        let result = futures_lite::FutureExt::catch_unwind(AssertUnwindSafe(future)).await;
        match result {
            Ok(value) => value,
            Err(payload) => {
                // Without its runner, there's no run left to end.
                if let Some(shared) = raiser.upgrade() {
                    shared.raise(payload);
                }
                // Never finishes: the runtime ends the run at its next check.
                pending().await
            }
        }
    };
    shared.executor.spawn(future)
}

/// The runner's side of a job, for the work it does inside itself.
pub(crate) struct JobNativeCtx {
    /// Weak, so a job holding its context doesn't keep the executor alive.
    /// Dropping that is what cancels the jobs nobody has a handle to.
    shared: Weak<Shared>,
}

impl JobNativeCtx {
    /// Spawns a sub-job of the running job onto the same executor, and
    /// returns its task.
    pub(crate) fn do_spawn<T, F>(&self, job: impl FnOnce(JobNativeCtx) -> F) -> Task<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        // The worker running a job holds the runner, and so does the cart as
        // it spawns one.
        let shared = self.shared.upgrade().expect("a running job's runner is alive");
        spawn_task(&shared, job)
    }
}

/// The native runner behind [`Jobs`](crate::Jobs).
#[derive(Debug)]
pub(crate) struct JobsNativeBackend {
    /// The name the workers' threads start with.
    #[allow(dead_code, reason = "identifies the runner in its Debug output")]
    name: String,

    /// The current tick, which the cart's handles compare against.
    tick: Tick,

    /// What the workers and every job share.
    shared: Arc<Shared>,

    /// Each worker's thread, and the runnable whose task its run waits on:
    /// dropping the runnable cancels that task, so the worker returns after
    /// its current poll.
    #[allow(dead_code, reason = "held for its drop, which stops the workers")]
    pool: Box<[(JoinHandle<Option<()>>, Runnable)]>,
}

impl JobsNativeBackend {
    /// Starts the runner's workers, as many as `settings` asks for and at
    /// least one, each named after `name`.
    pub(crate) fn new(name: &str, settings: JobsSettings) -> Self {
        let shared =
            Arc::new(Shared { executor: Executor::new(), panic: Mutex::new(None), panicked: AtomicBool::new(false) });

        // At least one, or no job would ever run.
        let thread_count = settings.workers.max(1);
        let pool = (0..thread_count)
            .map(|i| {
                let (stop, stopped) = async_task::spawn(pending::<()>(), |_| {});
                let shared = Arc::clone(&shared);
                (
                    std::thread::Builder::new()
                        .name(format!("{name}-job{i}"))
                        .spawn(move || block_on(shared.executor.run(stopped.fallible())))
                        .unwrap(),
                    stop,
                )
            })
            .collect::<Vec<_>>();

        Self { name: name.to_owned(), tick: Tick::new(), shared, pool: pool.into_boxed_slice() }
    }

    /// Advances the tick.
    pub(crate) const fn advance_tick(&mut self) {
        self.tick = self.tick.next();
    }

    /// Returns the current tick.
    #[must_use]
    pub(crate) const fn tick(&self) -> Tick {
        self.tick
    }

    /// Does nothing: native workers run jobs without a frame budget.
    #[allow(clippy::unused_self, reason = "matches the web signature, so the runtime calls both alike")]
    pub(crate) const fn frame_started(&self) {}

    /// Does nothing: native workers run jobs without a frame budget.
    #[allow(clippy::unused_self, reason = "matches the web signature, so the runtime calls both alike")]
    pub(crate) const fn set_min_budget(&self, _budget: Duration) {}

    /// Raises a job's panic on this thread, if one is waiting. The runtime
    /// calls it at every callback boundary, so a job's panic ends the run
    /// whether or not anything polls its handle. `resume_unwind` skips the
    /// panic hook, so the only report is the original one, from the worker.
    pub(crate) fn raise_pending_panic(&self) {
        if self.shared.panicked.swap(false, Ordering::AcqRel) {
            let payload = self.shared.panic.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(payload) = payload {
                std::panic::resume_unwind(payload);
            }
        }
    }

    /// Spawns one of the cart's jobs, whose handle shows its result from the
    /// tick after this one.
    pub(crate) fn do_spawn<T, F>(&self, job: impl FnOnce(JobNativeCtx) -> F) -> JobHandleInner<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        JobHandleInner::new(spawn_task(&self.shared, job), self.tick)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Barrier, mpsc};

    use crate::{
        JobHandle, RecvError,
        common::testing::{DropSignal, TIMEOUT, wait_until},
    };

    use super::*;

    /// Spawns `job` and returns its cart handle.
    fn spawn<T, F>(jobs: &mut JobsNativeBackend, job: impl FnOnce(JobNativeCtx) -> F) -> JobHandle<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        JobHandle::Waiting(jobs.do_spawn(job))
    }

    /// Returns whether the handle's job has finished, without taking its
    /// result or counting as a poll.
    fn is_finished<T>(handle: &JobHandle<T>) -> bool {
        match handle {
            JobHandle::Waiting(inner) => inner.task.is_finished(),
            JobHandle::Finished => panic!("the handle was already emptied"),
        }
    }

    /// Returns whether a job's panic is waiting for the runtime's check.
    fn has_panicked(jobs: &JobsNativeBackend) -> bool {
        jobs.shared.panicked.load(Ordering::Acquire)
    }

    /// Runs the runtime's check, and returns the payload it raised, if any.
    fn raised_panic(jobs: &JobsNativeBackend) -> Option<Box<dyn Any + Send>> {
        std::panic::catch_unwind(AssertUnwindSafe(|| jobs.raise_pending_panic())).err()
    }

    /// Returns the tick the busy-loop count is for, and the count.
    #[cfg(debug_assertions)]
    fn poll_count<T>(handle: &JobHandle<T>) -> (Tick, u32) {
        match handle {
            JobHandle::Waiting(inner) => (inner.last_tick, inner.last_count),
            JobHandle::Finished => panic!("the handle was already emptied"),
        }
    }

    #[test]
    fn a_result_shows_from_the_tick_after_the_spawn() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let mut handle = spawn(&mut jobs, |_| async { 7 });
        wait_until("the job finishes", || is_finished(&handle));

        // Finished, but still the spawn tick.
        assert!(matches!(handle.try_recv(jobs.tick), Err(RecvError::NotReady)));
        jobs.advance_tick();
        assert!(matches!(handle.try_recv(jobs.tick), Ok(7)));
        assert!(matches!(handle.try_recv(jobs.tick), Err(RecvError::Empty)));
    }

    #[test]
    fn an_unfinished_job_stays_waiting_in_later_ticks() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let mut handle = spawn(&mut jobs, |_| pending::<u32>());
        for _ in 0..3 {
            jobs.advance_tick();
            assert!(matches!(handle.try_recv(jobs.tick), Err(RecvError::NotReady)));
        }
    }

    #[test]
    fn dropping_a_handle_drops_its_job() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let (sender, dropped) = mpsc::channel();
        let signal = DropSignal(sender);
        let handle = spawn(&mut jobs, move |_| async move {
            let _signal = signal;
            pending::<()>().await;
        });
        drop(handle);
        dropped.recv_timeout(TIMEOUT).expect("the job's future is dropped");
    }

    /// Spawns a job that never ends but awaits `yield_if_due` between steps,
    /// as a long decode does, and waits until it has started. `signal` goes
    /// with the job's future.
    fn spawn_endless(jobs: &mut JobsNativeBackend, signal: Option<DropSignal>) -> JobHandle<()> {
        let (started, has_started) = mpsc::channel();
        let handle = spawn(jobs, move |_| async move {
            let _signal = signal;
            let _ = started.send(());
            loop {
                std::hint::spin_loop();
                crate::yield_if_due().await;
            }
        });
        has_started.recv_timeout(TIMEOUT).expect("the endless job starts");
        handle
    }

    #[test]
    fn a_dropped_job_stops_at_its_next_due_yield() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let (sender, dropped) = mpsc::channel();
        let handle = spawn_endless(&mut jobs, Some(DropSignal(sender)));

        // Without the yield, the loop never returns and the future is never
        // dropped.
        drop(handle);
        dropped.recv_timeout(TIMEOUT).expect("the job stops at a yield");
    }

    #[test]
    fn a_long_job_with_due_yields_lets_others_run_on_its_worker() {
        let settings = JobsSettings { workers: 1, ..JobsSettings::default() };
        let mut jobs = JobsNativeBackend::new("test", settings);
        let _endless = spawn_endless(&mut jobs, None);

        // The only worker is busy with the endless job, so this finishes only
        // if that job's yields give way.
        let quick = spawn(&mut jobs, |_| async { 7 });
        wait_until("the quick job finishes beside the endless one", || is_finished(&quick));
    }

    #[test]
    fn the_check_does_nothing_without_a_panic() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let handle = spawn(&mut jobs, |_| async { 7 });
        wait_until("the job finishes", || is_finished(&handle));
        assert!(raised_panic(&jobs).is_none());
    }

    #[test]
    fn a_jobs_panic_is_raised_at_the_next_check_without_polling() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let mut handle = spawn(&mut jobs, |_| async { panic!("boom") });
        wait_until("the job panics", || has_panicked(&jobs));

        // The handle never finishes, so the cart sees nothing until the check.
        jobs.advance_tick();
        assert!(matches!(handle.try_recv(jobs.tick), Err(RecvError::NotReady)));

        let payload = raised_panic(&jobs).expect("the check raises the job's panic");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom"));
        assert!(raised_panic(&jobs).is_none(), "a panic is raised once");
    }

    #[test]
    fn a_jobs_panic_is_raised_after_its_handle_is_dropped() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let handle = spawn(&mut jobs, |_| async { panic!("boom") });
        wait_until("the job panics", || has_panicked(&jobs));
        drop(handle);

        let payload = raised_panic(&jobs).expect("the check raises the job's panic");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"boom"));
    }

    #[test]
    fn only_the_first_panic_is_raised() {
        let jobs = JobsNativeBackend::new("test", JobsSettings::default());
        jobs.shared.raise(Box::new("first"));
        jobs.shared.raise(Box::new("second"));

        let payload = raised_panic(&jobs).expect("the check raises a panic");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"first"));
        assert!(raised_panic(&jobs).is_none(), "later panics are dropped");
    }

    #[test]
    fn a_panicking_job_leaves_every_worker_running() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let panicking = spawn(&mut jobs, |_| async { panic!("boom") });
        wait_until("the job panics", || has_panicked(&jobs));
        drop(panicking);

        // Each job blocks its worker at the barrier, so they only all finish
        // if every worker is still taking jobs.
        let workers = jobs.pool.len();
        let barrier = Arc::new(Barrier::new(workers));
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                spawn(&mut jobs, move |_| async move {
                    barrier.wait();
                })
            })
            .collect();
        wait_until("every worker passes the barrier", || handles.iter().all(is_finished));
    }

    #[test]
    fn the_workers_setting_sizes_the_pool_with_at_least_one() {
        let settings = |workers| JobsSettings { workers, ..JobsSettings::default() };
        assert_eq!(JobsNativeBackend::new("test", settings(3)).pool.len(), 3);
        assert_eq!(JobsNativeBackend::new("test", settings(0)).pool.len(), 1);
    }

    #[test]
    fn dropping_jobs_ends_its_workers() {
        let jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let shared = Arc::downgrade(&jobs.shared);
        drop(jobs);

        // The workers hold the only other references, so the shared state
        // goes once every one of them has returned.
        wait_until("every worker drops the shared state", || shared.upgrade().is_none());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_busy_loop_count_restarts_each_tick_and_counts_later_ticks() {
        let mut jobs = JobsNativeBackend::new("test", JobsSettings::default());
        let mut handle = spawn(&mut jobs, |_| pending::<()>());

        for _ in 0..3 {
            let _ = handle.try_recv(jobs.tick);
        }
        assert_eq!(poll_count(&handle), (jobs.tick, 3));

        jobs.advance_tick();
        for _ in 0..2 {
            let _ = handle.try_recv(jobs.tick);
        }
        assert_eq!(poll_count(&handle), (jobs.tick, 2));
    }
}
