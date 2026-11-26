//! Single-slot mailboxes that wake the winit event loop when a value arrives.
//!
//! These carry results from async work and wgpu callbacks back to the event
//! loop. The sender stores the value and calls
//! [`EventLoopProxy::wake_up`], and the runtime checks its mailboxes at the
//! start of every handler.

use std::sync::{Arc, Mutex, PoisonError};

use wgpu::WasmNotSend;
use winit::event_loop::EventLoopProxy;

/// Creates a mailbox whose sender wakes the event loop through `proxy`.
pub(crate) fn create_winit_mailbox<T>(proxy: EventLoopProxy) -> (WinitMailboxRx<T>, WinitMailboxTx<T>) {
    let mailbox = Arc::new(Mutex::new(None));
    (
        WinitMailboxRx{mailbox: Arc::clone(&mailbox)},
        WinitMailboxTx{mailbox, proxy}
    )
}

/// The sending half of a mailbox. Clones share the same slot.
#[derive(Debug)]
pub(crate) struct WinitMailboxTx<T> {
    /// The slot shared with the receiver.
    mailbox: Arc<Mutex<Option<T>>>,

    /// Wakes the event loop after a value is stored.
    proxy: EventLoopProxy,
}

// Implemented by hand because `#[derive(Clone)]` would require `T: Clone`.
// Cloning a sender only clones the `Arc` and the proxy, never a `T`, so
// senders for values that can't be cloned, such as the GPU request's result,
// can still be cloned.
impl<T> Clone for WinitMailboxTx<T> {
    fn clone(&self) -> Self {
        Self { mailbox: Arc::clone(&self.mailbox), proxy: self.proxy.clone() }
    }
}

impl<T> WinitMailboxTx<T> {

    /// Stores `v` and wakes the event loop, if the slot is empty.
    ///
    /// The first value is kept until it's received, so a value sent while
    /// the slot is full is handed back.
    ///
    /// # Errors
    ///
    /// Returns `v` if the slot already holds a value.
    pub(crate) fn try_send(&self, v: T) -> Result<(), T> {
        let mut slot = self.mailbox.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(v);
            std::mem::drop(slot);
            self.proxy.wake_up();
            Ok(())
        } else {
            Err(v)
        }
    }

}

/// The receiving half of a mailbox.
#[derive(Debug)]
pub(crate) struct WinitMailboxRx<T> {
    /// The slot shared with the senders.
    mailbox: Arc<Mutex<Option<T>>>,
}

impl<T> WinitMailboxRx<T> {

    /// Takes the waiting value, if there is one, emptying the slot.
    pub(crate) fn try_recv(&mut self) -> Option<T> {
        self.mailbox.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

}

/// Drives `request` to completion and delivers its output to the returned
/// mailbox, waking the event loop.
///
/// On native, the future is blocked on with `pollster` on a new thread. On
/// web, it's spawned onto the browser's microtask queue with
/// `wasm_bindgen_futures::spawn_local`.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) fn winit_mailbox_awaiting_on<T: WasmNotSend + 'static>(
    proxy: EventLoopProxy, 
    request: impl Future<Output = T> + WasmNotSend + 'static,
) -> WinitMailboxRx<T> {
    let (rx, tx) = create_winit_mailbox(proxy);
    std::thread::spawn(move || {
        let result = pollster::block_on(request);
        let _ = tx.try_send(result);
    });
    rx
}

/// Drives `request` to completion and delivers its output to the returned
/// mailbox, waking the event loop.
///
/// On native, the future is blocked on with `pollster` on a new thread. On
/// web, it's spawned onto the browser's microtask queue with
/// `wasm_bindgen_futures::spawn_local`.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) fn winit_mailbox_awaiting_on<T: WasmNotSend + 'static>(
    proxy: EventLoopProxy, 
    request: impl Future<Output = T> + WasmNotSend + 'static,
) -> WinitMailboxRx<T> {        
    let (rx, tx) = create_winit_mailbox(proxy);
    wasm_bindgen_futures::spawn_local(async move {
        let _ = tx.try_send(request.await);
    });
    rx
}