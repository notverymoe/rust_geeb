//! Collecting a future's output without an executor.

use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

/// Polls `future` once, without blocking, and returns its output if it's
/// ready.
///
/// Until GEEB has an executor, a cart keeps a read's future, pinned in a
/// `Box`, and calls this every tick: it returns `None` while the read is in
/// progress, and the result on the first tick after it finishes. The poll's
/// waker does nothing, since the next tick polls again anyway.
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
