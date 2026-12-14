//! A one-shot channel: one value, sent once from any thread and received as
//! a future.
//!
//! The native I/O thread answers each read, write and capture through one,
//! and on web each browser task does. On web, one also marks a `/save/`
//! operation's end, so the next can start: dropping the sender resolves the
//! receiver whether or not anything was sent. The channel never makes a waker of its own: it
//! keeps whichever one the last poll gave it, and wakes that when the value
//! arrives, so it works under any executor, or none.

use std::{
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

/// The state both ends share.
struct Slot<T> {
    /// The value, once sent and until received.
    value: Option<T>,

    /// The waker of the last poll that found no value.
    waker: Option<Waker>,

    /// Whether the sender is gone, having sent or not.
    sender_gone: bool,

    /// Whether the receiver is gone, so a value would never be read.
    receiver_gone: bool,
}

/// The sending end.
pub(crate) struct Sender<T>(Arc<Mutex<Slot<T>>>);

/// The receiving end: a future resolving to the value, or to `None` if the
/// sender was dropped without sending.
pub(crate) struct Receiver<T>(Arc<Mutex<Slot<T>>>);

/// Shows only the channel's state, without needing `T: Debug`.
impl<T> std::fmt::Debug for Slot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("has_value", &self.value.is_some())
            .field("sender_gone", &self.sender_gone)
            .field("receiver_gone", &self.receiver_gone)
            .finish_non_exhaustive()
    }
}

impl<T> std::fmt::Debug for Sender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Sender").field(&*lock(&self.0)).finish()
    }
}

impl<T> std::fmt::Debug for Receiver<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Receiver").field(&*lock(&self.0)).finish()
    }
}

/// Returns a new channel's two ends.
pub(crate) fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let slot = Arc::new(Mutex::new(Slot { value: None, waker: None, sender_gone: false, receiver_gone: false }));
    (Sender(Arc::clone(&slot)), Receiver(slot))
}

/// Locks `slot`. A panic while it was locked can't leave it inconsistent,
/// since every change is a single assignment, so poisoning is ignored.
fn lock<T>(slot: &Mutex<Slot<T>>) -> MutexGuard<'_, Slot<T>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T> Sender<T> {
    /// Returns whether the receiver was dropped, so sending is pointless.
    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.0).receiver_gone
    }

    /// Sends `value`. Dropping the sender, which this does, wakes the
    /// receiver.
    pub(crate) fn send(self, value: T) {
        lock(&self.0).value = Some(value);
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        // Take the waker under the lock, and wake after releasing it, so the
        // woken task never waits on the lock.
        let waker = {
            let mut slot = lock(&self.0);
            slot.sender_gone = true;
            slot.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Future for Receiver<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<T>> {
        // Checking for the value and storing the waker under one lock means
        // a send can't land between them and go unnoticed.
        let mut slot = lock(&self.0);
        if let Some(value) = slot.value.take() {
            return Poll::Ready(Some(value));
        }
        if slot.sender_gone {
            return Poll::Ready(None);
        }
        match &mut slot.waker {
            Some(waker) if waker.will_wake(cx.waker()) => {}
            waker => *waker = Some(cx.waker().clone()),
        }
        Poll::Pending
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        lock(&self.0).receiver_gone = true;
    }
}

/// Runs `future` to completion on this thread, parking between polls until
/// it's woken. For tests, which check the real wake path through it.
#[cfg(test)]
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    use std::{
        pin::pin,
        task::Wake,
        thread::{self, Thread},
    };

    /// Wakes by unparking the thread blocked on the future.
    struct Unpark(Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        thread::park();
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn a_sent_value_is_received() {
        let (sender, receiver) = channel();
        sender.send(7);
        assert_eq!(block_on(receiver), Some(7));
    }

    #[test]
    fn a_value_sent_from_another_thread_wakes_the_receiver() {
        let (sender, receiver) = channel();
        let sending = thread::spawn(move || sender.send(vec![1, 2, 3]));
        assert_eq!(block_on(receiver), Some(vec![1, 2, 3]));
        sending.join().expect("the sender doesn't panic");
    }

    #[test]
    fn a_sender_dropped_without_sending_gives_none() {
        let (sender, receiver) = channel::<u8>();
        drop(sender);
        assert_eq!(block_on(receiver), None);
    }

    #[test]
    fn the_sender_sees_a_dropped_receiver() {
        let (sender, receiver) = channel::<u8>();
        assert!(!sender.is_closed());
        drop(receiver);
        assert!(sender.is_closed());
    }

    #[test]
    fn the_send_wakes_the_waker_of_the_last_poll() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::task::Wake;

        /// Counts its wakes.
        struct Count(AtomicU32);

        impl Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let (sender, mut receiver) = channel();
        let first = Arc::new(Count(AtomicU32::new(0)));
        let second = Arc::new(Count(AtomicU32::new(0)));
        // As when a future moves to another task between polls.
        for count in [&first, &second] {
            let waker = Waker::from(Arc::clone(count));
            assert_eq!(Pin::new(&mut receiver).poll(&mut Context::from_waker(&waker)), Poll::Pending);
        }
        sender.send(1);
        assert_eq!(first.0.load(Ordering::Relaxed), 0);
        assert_eq!(second.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn polling_before_the_send_is_pending() {
        let (sender, mut receiver) = channel();
        let mut cx = Context::from_waker(Waker::noop());
        assert_eq!(Pin::new(&mut receiver).poll(&mut cx), Poll::Pending);
        sender.send(1);
        assert_eq!(Pin::new(&mut receiver).poll(&mut cx), Poll::Ready(Some(1)));
    }
}
