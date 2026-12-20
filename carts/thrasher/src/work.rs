//! Stand-ins for a loader's work: CPU time spent in steps, and a yield
//! between them, until GEEB has its own yield.

use std::{
    pin::Pin,
    task::{Context, Poll},
};

use geeb::time::{Duration, Instant};

/// Keeps the CPU busy for `duration`, as one step of a decode would.
pub(crate) fn spin(duration: Duration) {
    let start = Instant::now();
    while start.elapsed() < duration {
        std::hint::spin_loop();
    }
}

/// Returns a future that hands control back to the runner once, then
/// finishes.
pub(crate) const fn yield_now() -> YieldNow {
    YieldNow { yielded: false }
}

/// Finishes on its second poll, having woken itself after the first.
pub(crate) struct YieldNow {
    /// Whether it has yielded already.
    yielded: bool,
}

impl Future for YieldNow {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.yielded {
            Poll::Ready(())
        } else {
            self.yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}
