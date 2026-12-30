//! Helpers the crate's tests share.

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
    time::{Duration, Instant},
};

use async_task::{Runnable, Task};

use crate::{JobHandle, Jobs, RecvError};

/// How long a test waits on the workers before failing instead of hanging.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(5);

/// Sends on its channel when dropped, so a test sees a job's future go.
///
/// Make it before the job's future, and move it in: made inside the future,
/// it wouldn't exist yet if the job were cancelled before its first poll.
pub(crate) struct DropSignal(pub(crate) mpsc::Sender<()>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// A job's future that never finishes, so only cancelling it drops `signal`.
/// The signal goes in as the future is made, before its first poll.
pub(crate) async fn pend_with(signal: DropSignal) {
    std::future::pending::<()>().await;
    drop(signal);
}

/// Returns whether the handle's job has finished, without taking its result
/// or counting as a poll.
pub(crate) fn is_finished<T>(handle: &JobHandle<T>) -> bool {
    match handle {
        JobHandle::Waiting(inner) => inner.task.is_finished(),
        JobHandle::Finished => panic!("the handle was already emptied"),
    }
}

/// Returns a task for a job that returns 7, and the runnable that runs or,
/// dropped unrun, cancels it.
pub(crate) fn task() -> (Runnable, Task<u32>) {
    async_task::spawn(async { 7 }, |_| {})
}

/// Waits until `done` holds, and panics naming `what` if it doesn't within
/// the timeout.
pub(crate) fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < TIMEOUT, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Polls `handle` with the current tick until it gives its result, as a
/// cart would across ticks, and panics if it doesn't within the timeout.
pub(crate) fn wait_for<T, C>(handle: &mut JobHandle<T>, jobs: &Jobs<C>) -> T {
    let start = Instant::now();
    loop {
        match handle.try_recv(jobs.tick()) {
            Ok(value) => return value,
            Err(RecvError::NotReady) => assert!(start.elapsed() < TIMEOUT, "timed out waiting for the result"),
            Err(RecvError::Empty | RecvError::Cancelled) => panic!("the handle should still hold the result"),
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Runs the runtime's panic check until a job's panic comes out, as the
/// runtime does at each callback, and returns its payload; panics if none
/// does within the timeout.
pub(crate) fn raised_panic_within_timeout<C>(jobs: &Jobs<C>) -> Box<dyn Any + Send> {
    let start = Instant::now();
    loop {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| jobs.raise_pending_panic())) {
            return payload;
        }
        assert!(start.elapsed() < TIMEOUT, "timed out waiting for a job's panic");
        std::thread::sleep(Duration::from_millis(1));
    }
}
