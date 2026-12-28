//! The task and spawn tick behind a cart's [`JobHandle`](crate::JobHandle).

use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

use async_task::Task;

use crate::Tick;

/// Takes a finished task's output, or `None` if it was cancelled, such as by
/// its runner being dropped. A cancelled task also counts as finished, and
/// polling it as a plain `Task` would panic.
pub(crate) fn take_finished<T>(task: Task<T>) -> Option<T> {
    let mut task = task.fallible();
    let mut ctx = Context::from_waker(Waker::noop());
    match Pin::new(&mut task).poll(&mut ctx) {
        Poll::Ready(output) => output,
        Poll::Pending => unreachable!("only called once the task has finished"),
    }
}

/// What a waiting [`JobHandle`](crate::JobHandle) holds: the job's task and
/// the tick it was spawned in, plus the debug busy-loop count.
pub struct JobHandleInner<T> {
    /// The job's task, which gives its result once finished.
    pub(crate) task: Task<T>,

    /// The tick the job was spawned in, whose result it hides.
    pub(crate) tick: Tick,

    /// The tick `last_count` counts polls in.
    #[cfg(debug_assertions)]
    pub(crate) last_tick: Tick,

    /// How many times the handle has been polled in `last_tick`.
    #[cfg(debug_assertions)]
    pub(crate) last_count: u32,
}

impl<T> JobHandleInner<T> {
    /// How many polls within one tick count as a busy loop, which debug builds
    /// warn about once.
    const BUSY_LOOP_TICKS: u32 = 400;

    /// Returns the inner handle of a job spawned in `tick`.
    pub(crate) const fn new(task: Task<T>, tick: Tick) -> Self {
        Self {
            task,
            tick,

            #[cfg(debug_assertions)]
            last_tick: tick,

            #[cfg(debug_assertions)]
            last_count: 0,
        }
    }

    /// Returns whether the result may be taken in `tick`: the job has
    /// finished, or been cancelled, and `tick` is later than its spawn tick.
    /// Debug builds count the call towards the busy-loop warning.
    pub(crate) fn is_ready(&mut self, tick: Tick) -> bool {
        #[cfg(debug_assertions)]
        {
            if self.last_tick < tick {
                self.last_tick = tick;
                self.last_count = 0;
            }

            // A real busy loop never ends, so it would get past any count.
            self.last_count = self.last_count.saturating_add(1);
            if self.last_count == Self::BUSY_LOOP_TICKS {
                log::warn!("hot job wait loop detected, avoid this as it freezes web targets");
            }
        }
        tick > self.tick && self.task.is_finished()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::testing::task;

    #[cfg(debug_assertions)]
    #[test]
    fn a_busy_loop_never_overflows_its_count() {
        let (_runnable, task) = task();
        let tick = Tick::new();
        let mut handle = JobHandleInner::new(task, tick);
        handle.last_count = u32::MAX;
        assert!(!handle.is_ready(tick));
        assert_eq!(handle.last_count, u32::MAX);
    }

    #[test]
    fn a_completed_task_gives_its_output() {
        let (runnable, task) = task();
        runnable.run();
        assert_eq!(take_finished(task), Some(7));
    }

    #[test]
    fn a_cancelled_task_counts_as_finished_but_gives_nothing() {
        let (runnable, task) = task();
        drop(runnable);
        assert!(task.is_finished());
        assert_eq!(take_finished(task), None);
    }
}
