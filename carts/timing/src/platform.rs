//! What differs between native and web: the browser's own frame times, and
//! where the samples go.
//!
//! Each platform module provides the same four items: [`FrameClock`], which
//! reads the browser's frame times; [`NAME`], for the file name; `stamp`,
//! the wall-clock time in seconds, also for the file name; and `save`, which
//! puts the samples where they can be collected, which `geeb`'s files don't
//! reach: native writes into `target/timing/` with `std::fs`, and web
//! downloads a file.

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod native;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod web;

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) use native::{FrameClock, NAME, save, stamp};
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) use web::{FrameClock, NAME, save, stamp};

/// The browser's times for one frame. Both are always `None` on native.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct FrameTimes {
    /// `document.timeline.currentTime`, in milliseconds.
    pub(crate) timeline: Option<f64>,

    /// The timestamp the cart's own `requestAnimationFrame` callback received
    /// for this frame, in milliseconds.
    pub(crate) raf: Option<f64>,
}
