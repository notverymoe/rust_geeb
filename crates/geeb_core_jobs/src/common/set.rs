//! Sets of handles, which hand back each result with its key as it comes
//! in: [`JobSet`] for the cart, each tick, and [`SubJobSet`] for a job, as
//! soon as a sub-job finishes.

use std::{pin::Pin, task::Poll};

use crate::{
    JobHandle, RecvError, SubJobHandle, Tick,
    common::{JobHandleInner, take_finished},
};

/// The cart's handles to many jobs, which hands back each result, with
/// the key it was inserted under, once it's ready.
///
/// Each job's result shows from the tick after its own spawn, as through its
/// own handle. Dropping the set cancels every job still in it.
#[must_use = "dropping a job set cancels its jobs"]
pub struct JobSet<K, T> {
    /// Each job's key and inner handle, in no particular order.
    jobs: Vec<(K, JobHandleInner<T>)>,

    /// The indices `drain_ready` found ready, kept to reuse its allocation.
    to_remove: Vec<usize>,
}

impl<K, T> Default for JobSet<K, T> {
    fn default() -> Self {
        Self { jobs: Vec::default(), to_remove: Vec::default() }
    }
}

impl<K, T> FromIterator<(K, JobHandle<T>)> for JobSet<K, T> {
    fn from_iter<I: IntoIterator<Item = (K, JobHandle<T>)>>(iter: I) -> Self {
        let mut result = JobSet::<K, T>::default();
        result.insert_all(iter.into_iter());
        result
    }
}

impl<K, T> JobSet<K, T> {
    /// Adds every job `iter` gives, each under its key.
    ///
    /// # Panics
    ///
    /// If one of the handles is already empty, as [`insert`](Self::insert).
    pub fn insert_all(&mut self, iter: impl Iterator<Item = (K, JobHandle<T>)>) {
        let (hint_min, hint_max) = iter.size_hint();
        self.jobs.reserve(hint_max.unwrap_or(hint_min));
        for (k, h) in iter {
            self.insert(k, h);
        }
    }

    /// Adds a job under `k`.
    ///
    /// # Panics
    ///
    /// If the handle is already empty, its result taken or its cancellation
    /// reported, which is always a bug.
    pub fn insert(&mut self, k: K, h: JobHandle<T>) {
        let JobHandle::Waiting(h) = h else { panic!("cannot add finished job to set") };
        self.jobs.push((k, h));
    }

    /// Returns whether no job is left.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Returns how many jobs are left.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.jobs.len()
    }

    /// Takes every job whose result may be taken in `tick` out of the set,
    /// and returns each with its key: its result, or
    /// [`RecvError::Cancelled`] if it was cancelled before finishing. Check
    /// it once per callback, as a handle.
    pub fn drain_ready(&mut self, tick: Tick) -> Vec<(K, Result<T, RecvError>)> {
        self.to_remove.clear();
        for (i, (_, job)) in self.jobs.iter_mut().enumerate() {
            if job.is_ready(tick) {
                self.to_remove.push(i);
            }
        }

        let mut results = Vec::with_capacity(self.to_remove.len());
        for &i in self.to_remove.iter().rev() {
            let (k, job) = self.jobs.remove(i);
            results.push((k, take_finished(job.task).ok_or(RecvError::Cancelled)));
        }
        results
    }
}

impl<K: PartialEq, T> JobSet<K, T> {
    /// Takes the job under `k` out of the set and hands back its handle, so
    /// the cart can keep it or drop it to cancel it; `None` if no job has that
    /// key.
    pub fn remove(&mut self, k: &K) -> Option<JobHandle<T>> {
        self.jobs
            .iter()
            .enumerate()
            .find_map(|(i, (hk, _))| (k == hk).then_some(i))
            .map(|i| JobHandle::Waiting(self.jobs.remove(i).1))
    }
}

/// A job's handles to many sub-jobs, which hands back each result, with the
/// key it was inserted under, as soon as that sub-job finishes, such as
/// replies to many requests, handled as each comes back.
///
/// Dropping the set cancels every sub-job still in it. A sub-job cancelled
/// while in the set, which only happens as its runner goes away, never
/// finishes, so [`next`](Self::next) waits on it like any other.
#[must_use = "dropping a sub-job set cancels its sub-jobs"]
pub struct SubJobSet<K, T> {
    /// Each sub-job's key and handle, in no particular order.
    sub_jobs: Vec<(K, SubJobHandle<T>)>,
}

impl<K, T> Default for SubJobSet<K, T> {
    fn default() -> Self {
        Self { sub_jobs: Vec::new() }
    }
}

impl<K, T> FromIterator<(K, SubJobHandle<T>)> for SubJobSet<K, T> {
    fn from_iter<I: IntoIterator<Item = (K, SubJobHandle<T>)>>(iter: I) -> Self {
        Self { sub_jobs: iter.into_iter().collect() }
    }
}

impl<K, T> SubJobSet<K, T> {
    /// Adds every sub-job `iter` gives, each under its key.
    pub fn insert_all(&mut self, iter: impl IntoIterator<Item = (K, SubJobHandle<T>)>) {
        self.sub_jobs.extend(iter);
    }

    /// Adds a sub-job under `key`.
    pub fn insert(&mut self, key: K, handle: SubJobHandle<T>) {
        self.sub_jobs.push((key, handle));
    }

    /// Returns whether no sub-job is left.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.sub_jobs.is_empty()
    }

    /// Returns how many sub-jobs are left.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.sub_jobs.len()
    }

    /// Waits for the next sub-job to finish, and returns its key and result,
    /// taking it out of the set; `None` once the set is empty.
    ///
    /// Each wake checks every sub-job left, so draining a set of n sub-jobs
    /// takes on the order of n² checks: nothing for hundreds.
    #[allow(
        clippy::should_implement_trait,
        reason = "it waits, as a stream's `next` does, which `Iterator::next` can't"
    )]
    pub fn next(&mut self) -> impl Future<Output = Option<(K, T)>> + '_ {
        std::future::poll_fn(move |cx| {
            if self.sub_jobs.is_empty() {
                return Poll::Ready(None);
            }
            // Every sub-job not yet ready keeps the waker, so the first to
            // finish wakes the job and the next poll finds it.
            for i in 0..self.sub_jobs.len() {
                if let Poll::Ready(value) = Pin::new(&mut self.sub_jobs[i].1).poll(cx) {
                    let (key, _) = self.sub_jobs.swap_remove(i);
                    return Poll::Ready(Some((key, value)));
                }
            }
            Poll::Pending
        })
    }
}

impl<K: PartialEq, T> SubJobSet<K, T> {
    /// Takes the sub-job under `key` out of the set and hands back its
    /// handle, so the job can await it alone or drop it to cancel it; `None`
    /// if no sub-job has that key.
    pub fn remove(&mut self, key: &K) -> Option<SubJobHandle<T>> {
        let index = self.sub_jobs.iter().position(|(k, _)| k == key)?;
        Some(self.sub_jobs.swap_remove(index).1)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        task::{Context, Waker},
    };

    use super::*;
    use crate::{
        Jobs, JobsSettings,
        common::testing::{DropSignal, TIMEOUT, task, wait_for, wait_until},
        yield_if_due,
    };

    /// Returns whether the handle's job has finished, without taking its
    /// result or counting as a poll.
    fn is_finished<T>(handle: &JobHandle<T>) -> bool {
        matches!(handle, JobHandle::Waiting(inner) if inner.task.is_finished())
    }

    #[test]
    fn a_jobs_result_shows_from_the_tick_after_its_own_spawn() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), ());
        let first = jobs.spawn(|_| async { 1 });
        jobs.advance_tick();
        let second = jobs.spawn(|_| async { 2 });
        // Waited on the tasks themselves: a message sent from inside a job
        // can arrive before the job has returned.
        wait_until("both jobs finish", || is_finished(&first) && is_finished(&second));

        // Both have finished, but the second was spawned in this tick.
        let mut set: JobSet<_, _> = [("first", first), ("second", second)].into_iter().collect();
        let ready = set.drain_ready(jobs.tick());
        assert!(matches!(ready.as_slice(), [("first", Ok(1))]));

        jobs.advance_tick();
        let ready = set.drain_ready(jobs.tick());
        assert!(matches!(ready.as_slice(), [("second", Ok(2))]));
        assert!(set.is_empty());
    }

    #[test]
    fn a_cancelled_job_is_reported_once_then_gone() {
        let (runnable, task) = task();
        let mut set = JobSet::default();
        set.insert("cancelled", JobHandle::Waiting(JobHandleInner::new(task, Tick::new())));
        drop(runnable);

        let ready = set.drain_ready(Tick::new().next());
        assert!(matches!(ready.as_slice(), [("cancelled", Err(RecvError::Cancelled))]));
        assert!(set.is_empty());
        assert_eq!(set.drain_ready(Tick::new().next()), Vec::new());
    }

    #[test]
    fn removing_from_a_job_set_hands_back_a_live_handle() {
        let mut jobs = Jobs::new("test", JobsSettings::default(), ());
        let mut set = JobSet::default();
        set.insert("job", jobs.spawn(|_| async { 7 }));

        assert!(set.remove(&"missing").is_none());
        let mut handle = set.remove(&"job").expect("the job is in the set");
        assert!(set.is_empty());

        jobs.advance_tick();
        assert_eq!(wait_for(&mut handle, &jobs), 7);
    }

    #[test]
    fn dropping_a_job_set_cancels_its_jobs() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, dropped) = mpsc::channel();
        let signal = DropSignal(sender);
        let mut set = JobSet::default();
        set.insert(
            "endless",
            jobs.spawn(move |_| async move {
                let _signal = signal;
                std::future::pending::<()>().await;
            }),
        );

        drop(set);
        dropped.recv_timeout(TIMEOUT).expect("the job is dropped with the set");
    }

    #[test]
    #[should_panic(expected = "cannot add finished job to set")]
    fn adding_an_emptied_handle_to_a_job_set_panics() {
        JobSet::default().insert("emptied", JobHandle::<u32>::Finished);
    }

    #[test]
    fn next_gives_whichever_sub_job_is_ready_and_waits_while_none_is() {
        let (first_runnable, first) = task();
        let (second_runnable, second) = task();
        let mut set: SubJobSet<_, _> =
            [("first", SubJobHandle::new(first)), ("second", SubJobHandle::new(second))].into_iter().collect();
        let mut cx = Context::from_waker(Waker::noop());

        assert!(pin!(set.next()).poll(&mut cx).is_pending());

        // Only the second has run, so it comes out though it was added last.
        second_runnable.run();
        assert_eq!(pin!(set.next()).poll(&mut cx), Poll::Ready(Some(("second", 7))));

        first_runnable.run();
        assert_eq!(pin!(set.next()).poll(&mut cx), Poll::Ready(Some(("first", 7))));
        assert_eq!(pin!(set.next()).poll(&mut cx), Poll::Ready(None));
    }

    #[test]
    fn next_keeps_waiting_on_a_cancelled_sub_job() {
        let (runnable, cancelled) = task();
        drop(runnable);
        let mut set = SubJobSet::default();
        set.insert("cancelled", SubJobHandle::new(cancelled));

        let mut cx = Context::from_waker(Waker::noop());
        assert!(pin!(set.next()).poll(&mut cx).is_pending());
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn a_job_gets_each_sub_jobs_result_as_soon_as_it_finishes() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, got) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            // The slow sub-job only finishes once the job has had the quick
            // one's result, so the quick one must come out first, though it
            // was added second. Sub-jobs finished by the same wake come out
            // in whatever order the set checks them, so the test keeps them
            // from finishing together.
            let release = Arc::new(AtomicBool::new(false));
            let slow = {
                let release = Arc::clone(&release);
                ctx.spawn(move |_| async move {
                    while !release.load(Ordering::Acquire) {
                        yield_if_due().await;
                    }
                    "slow reply"
                })
            };
            let quick = ctx.spawn(|_| async { "quick reply" });

            let mut set: SubJobSet<_, _> = [("slow", slow), ("quick", quick)].into_iter().collect();
            let first = set.next().await;
            release.store(true, Ordering::Release);
            let second = set.next().await;
            let _ = sender.send((first, second, set.next().await));
        });

        assert_eq!(got.recv_timeout(TIMEOUT), Ok((Some(("quick", "quick reply")), Some(("slow", "slow reply")), None)),);
    }

    #[test]
    fn removing_from_a_sub_job_set_hands_back_the_sub_jobs_handle() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, got) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            let mut set = SubJobSet::default();
            set.insert("sub-job", ctx.spawn(|_| async { 7 }));
            let missing = set.remove(&"missing").is_none();
            let handle = set.remove(&"sub-job").expect("the sub-job is in the set");
            let _ = sender.send((missing, set.is_empty(), handle.await));
        });

        assert_eq!(got.recv_timeout(TIMEOUT), Ok((true, true, 7)));
    }

    #[test]
    fn dropping_a_sub_job_set_cancels_its_sub_jobs() {
        let jobs = Jobs::new("test", JobsSettings::default(), ());
        let (sender, dropped) = mpsc::channel();
        let _handle = jobs.spawn(move |ctx| async move {
            let set: SubJobSet<_, ()> = (0..3)
                .map(|i| {
                    let signal = DropSignal(sender.clone());
                    let sub_job = ctx.spawn(move |_| async move {
                        let _signal = signal;
                        std::future::pending::<()>().await;
                    });
                    (i, sub_job)
                })
                .collect();
            drop(set);
        });

        for _ in 0..3 {
            dropped.recv_timeout(TIMEOUT).expect("every sub-job is dropped with the set");
        }
    }
}
