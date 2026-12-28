//! The slice each poll of a job gets, and the yield that reads it.
//!
//! Before every poll, the runner stores when the poll's slice ends: natively
//! a wrapper around each job does, and on web the drain does before each
//! run. A thread-local is enough to keep runners apart, since one thread
//! only ever polls one job at a time.

use std::{
    cell::Cell,
    pin::Pin,
    task::{Context, Poll},
};
use web_time::{Duration, Instant};

/// Gives way to other work if the current poll's slice is up, and otherwise
/// finishes at once.
///
/// Await it between the steps of long work, such as a decoder's row chunks,
/// since a job can only be paused between polls. While the slice has time,
/// it costs a clock read. Once the slice is up, the job goes to the back of
/// the queue: natively, other jobs on its worker take a turn and a cancelled
/// job stops here; on web, the frame also gets its thread back once the
/// drain's time is up.
///
/// It always finishes by its second poll, so it never holds a job back for
/// more than one turn of the queue. With no slice set, such as outside a
/// runner, it gives way once. For a yield that always gives way, use
/// futures-lite's `yield_now`.
pub const fn yield_if_due() -> impl Future<Output = ()> {
    YieldIfDue { yielded: false }
}

thread_local! {
    /// When the slice of the poll running on this thread ends, if a runner
    /// has set one.
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Starts a slice for the poll about to run, from now. See
/// [`update_task_deadline_at`]. Only the native runner needs it: the web
/// drain has already read the clock.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) fn update_task_deadline(slice: Duration, budget_deadline: Option<Instant>) {
    update_task_deadline_at(Instant::now(), slice, budget_deadline);
}

/// Starts a slice for the poll about to run, from `at`, for a caller that
/// has already read the clock. On web, the slice never ends after
/// `budget_deadline`, the drain's own deadline; natively it's ignored.
#[allow(unused_variables, reason = "budget_deadline is only unused on native")]
pub(crate) fn update_task_deadline_at(at: Instant, slice: Duration, budget_deadline: Option<Instant>) {
    let slice_deadline = at + slice;

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    DEADLINE.set(Some(slice_deadline));

    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    DEADLINE.set(Some(slice_deadline.min(budget_deadline.unwrap_or(slice_deadline))));
}

/// The future [`yield_if_due`] returns.
#[must_use]
struct YieldIfDue {
    /// Set once it has given way, so the next poll finishes.
    yielded: bool,
}

impl Future for YieldIfDue {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if self.yielded || DEADLINE.get().is_some_and(|d| Instant::now() < d) {
            return Poll::Ready(());
        }
        self.yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        task::{Wake, Waker},
    };

    use super::*;

    /// Counts its wakes, so a test sees a yield ask to be polled again.
    struct CountingWaker(AtomicUsize);

    impl Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Polls a fresh `yield_if_due` until it finishes, and returns how many
    /// polls that took and how many times it woke its task.
    fn run_yield() -> (usize, usize) {
        let counter = Arc::new(CountingWaker(AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&counter));
        let mut cx = Context::from_waker(&waker);
        let mut future = pin!(yield_if_due());
        let mut polls = 1;
        while future.as_mut().poll(&mut cx).is_pending() {
            polls += 1;
            assert!(polls <= 2, "a yield finishes by its second poll");
        }
        (polls, counter.0.load(Ordering::Relaxed))
    }

    #[test]
    fn finishes_at_once_while_the_slice_has_time() {
        update_task_deadline_at(Instant::now(), Duration::from_secs(60), None);
        assert_eq!(run_yield(), (1, 0));
    }

    #[test]
    fn yields_once_and_wakes_itself_when_the_slice_is_up() {
        update_task_deadline_at(Instant::now(), Duration::ZERO, None);
        assert_eq!(run_yield(), (2, 1));
    }

    #[test]
    fn yields_once_with_no_deadline_set() {
        DEADLINE.set(None);
        assert_eq!(run_yield(), (2, 1));
    }

    #[test]
    fn the_deadline_is_the_slice_after_the_given_time() {
        let at = Instant::now();
        update_task_deadline_at(at, Duration::from_millis(5), None);
        assert_eq!(DEADLINE.get(), Some(at + Duration::from_millis(5)));
    }

    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    #[wasm_bindgen_test::wasm_bindgen_test]
    fn a_slice_ends_no_later_than_its_drain() {
        let ms = Duration::from_millis;
        let at = Instant::now();
        update_task_deadline_at(at, ms(5), Some(at + ms(1)));
        assert_eq!(DEADLINE.get(), Some(at + ms(1)));
        update_task_deadline_at(at, ms(5), Some(at + ms(9)));
        assert_eq!(DEADLINE.get(), Some(at + ms(5)));
    }
}
