//! Good Enough Engine Basics: a code-only game framework.
//!
//! A game is a cart: a type implementing [`Cart`], started with
//! [`geeb_main!`]. GEEB owns the window, the event loop and the GPU. It
//! creates the cart once the GPU is ready, then calls [`Cart::tick`] to
//! advance the game and [`Cart::draw`] to draw it into GEEB's virtual
//! framebuffer, both through a [`CartCtx`], and scales the framebuffer onto
//! the window. `tick` keeps running when nothing can be drawn, such as while
//! the window is minimised.
//!
//! # Features
//!
//! - `expect-compressed-textures`, on by default: warns at startup if the
//!   device has no compressed texture formats, which usually means the cart's
//!   [`FeatureSettings`](config::FeatureSettings) replaced the defaults. Turn
//!   it off if the cart does without them on purpose.
//! - `capture`: adds [`CartCtx`]'s `request_capture`, which saves a frame as a
//!   PNG.
//! - `diagnostics`: adds the `diagnostics` module, whose requests make GEEB
//!   destroy and recreate the surface, simulate surface results and lose the
//!   device on purpose, so a diagnostic cart can test the runtime's recovery.

#![forbid(unsafe_code)]

// Bridge tracing to logging
use tracing as _;

// Temp options during development
// #![allow(unreachable_pub)]
// #![allow(missing_docs)]
// #![allow(clippy::missing_errors_doc)]
// #![allow(clippy::missing_panics_doc)]
// #![allow(dead_code)]
// #![allow(clippy::empty_structs_with_brackets)]

mod cart;
pub mod config;
pub mod entry;
mod logger;
mod runtime;

pub use wgpu;

/// Time types that work on every platform: `std::time` on native, and
/// `web_time` on web, where `std::time::Instant::now` panics.
///
/// On web, `Instant` reads `performance.now()`, which browsers coarsen: to
/// 1 ms in Firefox, and to 100 µs plus jitter in Chrome without cross-origin
/// isolation. Anything a cart measures with these types has that resolution
/// there. A redraw's `dt` comes from the document timeline instead, which
/// counts the display's refreshes (rounded to 1 ms in Firefox), so a slow
/// frame isn't followed by a catch-up burst.
pub mod time;

pub use cart::{Cart, CartCtx, CartEvent, CartInit, CartReport, PreparedCart};

/// The controller carts read each tick, through
/// [`CartCtx::controller_for`]: a fixed core of buttons, sticks and
/// triggers, plus a right analog in the mode the cart requests.
pub mod input {
    pub use geeb_core_input::{Axis, Axis2, Controller, Cursor, Digital, Modular, ModularMode, Pad};
}

/// The cart's files, through [`CartCtx::files`]: `/data/` and `/save/` in
/// one namespace, read and written as futures, and the cart's NVRAM, a small
/// synchronous blob for checkpoints. Paths are in [`files::path`].
pub mod files {
    pub use geeb_core_files::{
        DirBaseNative, DirBaseWeb, Files, FilesError, FilesNativeSettings, FilesResult, FilesSettings,
        FilesWebSettings, InvalidPathReason, NVRAM_CAP, NvramError, PartialRead, PlatformError, path,
    };
}

pub mod jobs;

pub use runtime::perfmon::PerfMon;

#[cfg(feature = "capture")]
pub use geeb_core_wgpu::CaptureTarget;

/// Requests and startup settings that exercise the runtime's failure paths.
///
/// A diagnostic cart queues a [`Diagnostic`](crate::diagnostics::Diagnostic)
/// from any context with `queue_diagnostic`, and sets
/// [`StartupDiagnostics`](crate::diagnostics::StartupDiagnostics) in its config to test
/// what happens while the GPU request is pending. Debug controls read
/// [`raw_input`](crate::diagnostics::raw_input)'s events through
/// `CartCtx::raw_input`.
#[cfg(feature = "diagnostics")]
pub mod diagnostics {
    pub use crate::runtime::diagnostics::{Diagnostic, PendingSurface, StartupDiagnostics};
    pub use crate::runtime::frame_timing::{FrameCheckpoints, FrameTiming};
    pub use geeb_core_wgpu::SimulatedAcquire;

    /// Raw input events, as every backend emits them, for debug controls.
    pub use geeb_core_input::backend as raw_input;
}
