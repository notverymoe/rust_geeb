//! [`JobHandle`], the cart's handle to a job.

use crate::{
    Tick,
    common::{JobHandleInner, RecvError, take_finished},
};

/// A cart's handle to a job, which hands over its result once.
///
/// Dropping it cancels the job, which stops at its next await.
#[must_use]
pub enum JobHandle<T> {
    /// The result was taken, or the job was cancelled.
    Finished,

    /// The job is running, or its result is waiting to be taken.
    Waiting(JobHandleInner<T>),
}

impl JobHandle<()> {
    /// Lets the job run to its end without a handle.
    pub(crate) fn detach(self) {
        if let Self::Waiting(handle) = self {
            handle.task.detach();
        }
    }
}

impl<T> JobHandle<T> {
    /// Takes the job's result, if it has finished and `tick` is later than
    /// the tick it was spawned in. Pass the current tick from the cart's
    /// context.
    ///
    /// Poll it once per callback at most: polling in a loop waiting for the
    /// result never ends on web, where the job can't run until the callback
    /// returns. Debug builds warn when a handle is polled many times within
    /// one tick.
    ///
    /// # Errors
    ///
    /// [`RecvError::NotReady`] while the job runs, or in the tick it was
    /// spawned in; [`RecvError::Cancelled`] once, if it was cancelled before
    /// finishing; and [`RecvError::Empty`] after the result or the
    /// cancellation has been handed over.
    pub fn try_recv(&mut self, tick: Tick) -> Result<T, RecvError> {
        match std::mem::replace(self, JobHandle::Finished) {
            JobHandle::Finished => Err(RecvError::Empty),
            JobHandle::Waiting(mut handle) => {
                if handle.is_ready(tick) {
                    take_finished(handle.task).ok_or(RecvError::Cancelled)
                } else {
                    *self = JobHandle::Waiting(handle);
                    Err(RecvError::NotReady)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::testing::task;

    #[test]
    fn a_cancelled_jobs_handle_reports_it_once_then_is_empty() {
        let (runnable, task) = task();
        let mut handle = JobHandle::Waiting(JobHandleInner::new(task, Tick::new()));
        drop(runnable);
        assert!(matches!(handle.try_recv(Tick::new().next()), Err(RecvError::Cancelled)));
        assert!(matches!(handle.try_recv(Tick::new().next()), Err(RecvError::Empty)));
    }
}
