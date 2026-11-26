//! GPU setup and surface presentation for GEEB.
//!
//! This crate owns everything between a window handle and a presented frame:
//! creating the wgpu instance, requesting the adapter and device, creating
//! and configuring surfaces, and acquiring and presenting surface textures,
//! including recovering from outdated, suboptimal and lost surfaces.
//!
//! It deliberately has no windowing dependency. The runtime (`geeb`) owns
//! the window and the event loop, converts its window into a
//! [`wgpu::SurfaceTarget`], reports sizes as plain integers, and drives the
//! GPU request future on its own executor. [`WgpuCtx`] decides what has to
//! happen to the GPU and surface state, and the runtime decides when.
//!
//! # Features
//!
//! - `diagnostics`: adds `SimulatedAcquire` and `WgpuCtx::simulate_acquire`,
//!   which make the next acquire report a chosen surface result, so the
//!   runtime's recovery paths can be tested without a real surface failure.

#![forbid(unsafe_code)]

mod context;
mod frame;
mod gpu;
mod settings;
mod surface;

pub use settings::PresentSettings;
pub use context::{WgpuCtx, GpuMessages};
pub use frame::{SkipReason, Acquire, AcquireError, Frame};
pub use gpu::{GpuState, GpuError};

#[cfg(feature = "diagnostics")]
pub use context::diagnostics::SimulatedAcquire;