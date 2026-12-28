//! Collecting a future's output without an executor.

use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

/// Polls `future` once, without blocking, and returns its output if it's
/// ready.
///
/// It's for `geeb`'s captures, which run outside any job: it keeps a write's
/// future, pinned in a `Box`, and calls this before every run. That returns
/// `None` while the write is in progress, and the result once it's finished.
/// The poll's waker does nothing, since the next run polls again anyway.
/// Carts await their files in jobs instead.
///
/// Once this has returned `Some`, drop the future rather than polling it
/// again: most futures panic if polled after finishing.
#[must_use]
pub fn poll_once<F: Future + ?Sized>(future: Pin<&mut F>) -> Option<F::Output> {
    match future.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => Some(output),
        Poll::Pending => None,
    }
}
