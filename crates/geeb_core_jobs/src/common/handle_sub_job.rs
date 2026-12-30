//! [`SubJobHandle`], what a job awaits a sub-job through, and [`join_all`].

use std::{
    pin::Pin,
    task::{Context, Poll},
};

use async_task::{FallibleTask, Task};

/// A job's handle to a job it spawned, or to a cart's job it took over,
/// which it awaits for the result.
///
/// The result comes as soon as the job finishes, with no tick delay: the
/// tick only times what the cart sees. Dropping the handle cancels the job,
/// which stops at its next await, so a job's sub-jobs are cancelled with it.
///
/// A job cancelled while awaited, which only happens while its runner goes
/// away, never finishes: the job awaiting it is about to be dropped too.
#[must_use = "dropping a sub-job handle cancels its job"]
pub struct SubJobHandle<T> {
    /// The job's task, which gives `None` once it has been cancelled.
    task: FallibleTask<T>,
}

impl<T> SubJobHandle<T> {
    /// Returns a handle awaiting `task`.
    pub(crate) fn new(task: Task<T>) -> Self {
        Self { task: task.fallible() }
    }
}

impl SubJobHandle<()> {
    /// Lets the job run to its end without a handle.
    pub(crate) fn detach(self) {
        self.task.detach();
    }
}

impl<T> Future for SubJobHandle<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match Pin::new(&mut self.task).poll(cx) {
            Poll::Ready(Some(value)) => Poll::Ready(value),
            // Cancelled: stays pending, and never wakes the awaiting job.
            Poll::Ready(None) | Poll::Pending => Poll::Pending,
        }
    }
}

/// Awaits every handle, giving their results in the order given. The
/// sub-jobs all run meanwhile, so this takes as long as the slowest.
pub async fn join_all<T>(handles: impl IntoIterator<Item = SubJobHandle<T>>) -> Vec<T> {
    // Collected first: a lazy iterator, such as a `map` that spawns, would
    // otherwise spawn each sub-job only once the one before it had finished.
    let handles: Vec<_> = handles.into_iter().collect();
    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        results.push(handle.await);
    }
    results
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        task::Waker,
    };

    use super::*;
    use crate::{
        Jobs, JobsSettings,
        common::testing::{DropSignal, TIMEOUT, task},
        yield_if_due,
    };

    /// Polls `handle` once with a waker that does nothing.
    fn poll_sub_job(handle: &mut SubJobHandle<u32>) -> Poll<u32> {
        Pin::new(handle).poll(&mut Context::from_waker(Waker::noop()))
    }

    #[test]
    fn a_sub_job_handle_gives_its_finished_jobs_output() {
        let (runnable, task) = task();
        runnable.run();
        assert_eq!(poll_sub_job(&mut SubJobHandle::new(task)), Poll::Ready(7));
    }

    #[test]
    fn a_sub_job_handle_to_a_cancelled_job_never_finishes() {
        let (runnable, task) = task();
        drop(runnable);
        let mut handle = SubJobHandle::new(task);
        // Polled again, as a job woken by something else would poll it.
        assert_eq!(poll_sub_job(&mut handle), Poll::Pending);
        assert_eq!(poll_sub_job(&mut handle), Poll::Pending);
    }

    #[test]
    fn join_all_gives_results_in_the_order_given() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, got) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            let results = join_all((0..8_u32).map(|i| ctx.spawn(move |_| async move { i * 10 }))).await;
            let _ = sender.send(results);
        });
        assert_eq!(got.recv_timeout(TIMEOUT), Ok((0..8).map(|i| i * 10).collect()));
    }

    #[test]
    fn join_all_starts_every_sub_job_before_waiting_on_the_first() {
        // One worker, so the sub-jobs can only both progress by taking turns.
        let settings = JobsSettings { workers: 1, ..JobsSettings::default() };
        let jobs = Jobs::new("test", settings, ());
        let (sender, got) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            let flag = Arc::new(AtomicUsize::new(0));
            // The first sub-job waits for the second, so a join that only
            // spawned the second once the first had finished would never end.
            // The iterator is lazy, as `map` is.
            let sub_jobs = (0..2).map(|i| {
                let flag = Arc::clone(&flag);
                ctx.spawn(move |_| async move {
                    if i == 0 {
                        while flag.load(Ordering::Acquire) == 0 {
                            yield_if_due().await;
                        }
                    } else {
                        flag.store(1, Ordering::Release);
                    }
                    i
                })
            });
            let _ = sender.send(join_all(sub_jobs).await);
        });
        assert_eq!(got.recv_timeout(TIMEOUT), Ok(vec![0, 1]));
    }

    #[test]
    fn dropping_a_job_in_join_all_cancels_every_sub_job() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, dropped) = mpsc::channel();
        let (spawned, has_spawned) = mpsc::channel();
        let handle = jobs.spawn(move |ctx| async move {
            let sub_jobs: Vec<_> = (0..3)
                .map(|_| {
                    let signal = DropSignal(sender.clone());
                    ctx.spawn(move |_| async move {
                        let _signal = signal;
                        std::future::pending::<()>().await;
                    })
                })
                .collect();
            let _ = spawned.send(());
            join_all(sub_jobs).await;
        });
        has_spawned.recv_timeout(TIMEOUT).expect("the job spawns its sub-jobs");

        drop(handle);
        for _ in 0..3 {
            dropped.recv_timeout(TIMEOUT).expect("every sub-job is dropped with its job");
        }
    }
}
