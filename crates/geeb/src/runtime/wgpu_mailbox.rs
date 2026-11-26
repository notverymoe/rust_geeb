//! Everything wgpu delivers to the runtime from outside the event loop: the
//! GPU request's result, uncaptured errors and device loss.

use std::sync::Arc;

use geeb_wgpu::{GpuError, GpuMessages, GpuState};
use thiserror::Error;
use wgpu::WasmNotSend;
use winit::event_loop::EventLoopProxy;

use crate::runtime::async_mailbox::{WinitMailboxRx, WinitMailboxTx, create_winit_mailbox, winit_mailbox_awaiting_on};

/// A message from one of the device's callbacks.
#[derive(Debug)]
pub(crate) enum WgpuMailboxMessage {
    /// An uncaptured error's message.
    ErrorMessage(String),

    /// The message wgpu reported when the device was lost.
    LostMessage(String),
}

/// An error from receiving the GPU request's result.
#[derive(Debug, Error)]
pub(crate) enum GpuRecvError {
    /// The request's mailbox delivered a second result after the first had
    /// already been received. This means a bug in the runtime.
    #[error("expected to only receive one gpu state per `wait_for_gpu` call")]
    ReceivedGpuMoreThanOnce(Result<GpuState, GpuError>),
}

/// The mailboxes for one GPU request, and the callbacks that feed them.
struct WgpuMailboxInner {
    /// The device callbacks, handed out with the GPU when it arrives.
    tx_messages: Option<GpuMessages>,

    /// Receives the GPU request's result.
    rx_gpu:   Option<WinitMailboxRx<Result<GpuState, GpuError>>>,

    /// Receives uncaptured error messages.
    rx_error: WinitMailboxRx<String>,

    /// Receives the device-lost message.
    rx_lost:  WinitMailboxRx<String>,

    /// A sender for the device-lost mailbox, for simulating device loss.
    #[cfg(feature = "diagnostics")]
    tx_lost: WinitMailboxTx<String>,
}

/// Receives the GPU and wgpu's messages on the event loop.
///
/// Each mailbox holds one message, and a message arriving while it's full is
/// logged and dropped. Every message is fatal, so only the first matters.
pub(crate) struct WgpuMailbox {
    /// The mailboxes, once the GPU has been requested.
    inner: Option<WgpuMailboxInner>,
}

impl WgpuMailbox {

    /// Creates the mailbox with nothing requested.
    pub(crate) const fn new() -> Self {
        Self { inner: None }
    }

    /// Starts driving the GPU request, and creates the callbacks the device
    /// will report through.
    ///
    /// Each message wakes the event loop through `proxy`.
    pub(crate) fn wait_for_gpu(
        &mut self,
        request: impl Future<Output = Result<GpuState, GpuError>> + WasmNotSend + 'static,
        proxy: EventLoopProxy
    ) {
        let rx_gpu = Some(winit_mailbox_awaiting_on(proxy.clone(), request));

        #[cfg(feature = "diagnostics")]
        let (rx_lost, tx_lost, on_lost) = create_on_lost_callback(proxy.clone());

        #[cfg(not(feature = "diagnostics"))]
        let (rx_lost, _tx_lost, on_lost) = create_on_lost_callback(proxy.clone());

        let (rx_error, on_error) = create_on_error_callback(proxy);
        self.inner = Some(WgpuMailboxInner{ 
            tx_messages: Some(GpuMessages{ on_error, on_lost }),
            rx_gpu,
            rx_error,
            rx_lost,

            #[cfg(feature = "diagnostics")]
            tx_lost,
        });

        
    }

    /// Takes the GPU request's result if it has arrived, together with the
    /// callbacks to install on the device.
    ///
    /// # Errors
    ///
    /// Returns [`GpuRecvError::ReceivedGpuMoreThanOnce`] if a result arrives
    /// after one has already been taken.
    pub(crate) fn try_recv_gpu(&mut self) -> Result<Option<(Result<GpuState, GpuError>, GpuMessages)>, GpuRecvError> {
        if let Some(inner) = &mut self.inner {
            if let Some(gpu) = inner.rx_gpu.as_mut().and_then(WinitMailboxRx::try_recv) { 
                return match inner.tx_messages.take() {
                    Some(messages) => Ok(Some((gpu, messages))),
                    None => Err(GpuRecvError::ReceivedGpuMoreThanOnce(gpu))
                }
            }
        }
        Ok(None)
    }

    /// Takes the next waiting message, if there is one.
    ///
    /// Device loss comes before errors, because a lost device often produces
    /// errors too, and the loss is the cause worth reporting.
    pub(crate) fn next_message(&mut self) -> Option<WgpuMailboxMessage> {
        if let Some(inner) = &mut self.inner {
            if let Some(msg) = inner.rx_lost.try_recv() { 
                return Some(WgpuMailboxMessage::LostMessage(msg)); 
            }
            if let Some(msg) = inner.rx_error.try_recv() { 
                return Some(WgpuMailboxMessage::ErrorMessage(msg)); 
            }
        }
        None
    }

    /// Delivers `message` as if the device-lost callback had been called.
    ///
    /// Does nothing if the GPU hasn't been requested, or a device-lost
    /// message is already waiting.
    #[cfg(feature = "diagnostics")]
    pub(crate) fn simulate_device_lost(&mut self, message: &str) {
        if let Some(inner) = &self.inner {
            let _ = inner.tx_lost.try_send(message.to_owned());
        }
    }

}

/// Creates the device-lost mailbox and the callback that sends to it.
///
/// The extra sender lets diagnostics simulate a device loss.
pub(crate) fn create_on_lost_callback(
    proxy: EventLoopProxy,
) -> (WinitMailboxRx<String>, WinitMailboxTx<String>, Box<dyn Fn(String) + Send + 'static>) {
    let (rx, tx) = create_winit_mailbox(proxy);
    let callback_tx = tx.clone();
    let callback = Box::new(move |message: String| {
        if let Err(dropped) = callback_tx.try_send(message) {
            log::error!("geeb wgpu-lost mailbox still occupied, dropping new message {dropped}");
        }
    });
    (rx, tx, callback)
}

/// Creates the uncaptured-error mailbox and the handler that sends to it.
///
/// Errors are converted to strings in the handler, because `wgpu::Error`
/// isn't `Send` on web.
pub(crate) fn create_on_error_callback(proxy: EventLoopProxy) -> (WinitMailboxRx<String>, Arc<dyn wgpu::UncapturedErrorHandler>) {
    let (rx, tx) = create_winit_mailbox(proxy);
    (
        rx,
        Arc::new(move |error: wgpu::Error| {
            match tx.try_send(error.to_string()) {
                Ok(()) => {},
                Err(e) => log::error!("geeb wgpu-error mailbox still occupied, dropping new message {e}")
            }
        })
    )
}
