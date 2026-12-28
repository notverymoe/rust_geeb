//! GPU setup and surface presentation for GEEB.
//!
//! This crate owns everything between a window handle and a presented frame:
//! creating the wgpu instance, requesting the adapter and device, creating
//! and configuring surfaces, and acquiring and presenting surface textures,
//! including recovering from outdated, suboptimal and lost surfaces. It also
//! owns the virtual framebuffer the cart renders into, and the present pass
//! that draws it onto the surface, encoded for the surface's format
//! ([`Presenter`] and [`Framebuffer`]).
//!
//! It deliberately has no windowing dependency. The runtime (`geeb`) owns
//! the window and the event loop, converts its window into a
//! [`wgpu::SurfaceTarget`], reports sizes as plain integers, and drives the
//! GPU request future on its own executor. [`WgpuCtx`] decides what has to
//! happen to the GPU and surface state, and the runtime decides when.
//!
//! # Startup
//!
//! 1. [`WgpuCtx::new`] creates the instance, with nothing requested.
//! 2. The first [`WgpuCtx::surface_available`] creates the surface and
//!    returns the GPU request, made against that surface so the adapter can
//!    present to it. The runtime drives it to completion.
//! 3. [`WgpuCtx::gpu_arrived`] takes the result. The surface is configured
//!    as soon as the GPU is ready and the size is non-zero, whichever comes
//!    last, and from then on [`WgpuCtx::can_present`] is true.
//! 4. The runtime creates a [`Presenter`], whose [`Framebuffer`] lives as
//!    long as the GPU.
//!
//! # One frame
//!
//! 1. [`WgpuCtx::acquire`] applies any pending resize, then acquires a
//!    surface texture, handling suboptimal, outdated and lost surfaces
//!    itself. It returns a [`Frame`], a skip with its reason, or a lost
//!    surface for the runtime to recreate.
//! 2. [`Presenter::prepare`], with the frame, replaces the framebuffer if a
//!    new one was requested, and rebuilds the present's bind group and
//!    pipeline if they're stale.
//! 3. The cart records its work into the framebuffer.
//! 4. [`Presenter::record`] adds the present pass to the same encoder, and
//!    the runtime submits it.
//! 5. [`Frame::present`] presents the texture.
//!
//! A run with no frame, such as the fallback tick, does steps 2 and 3 only,
//! and submits work that's never presented.
//!
//! # Features
//!
//! - `diagnostics`: adds `SimulatedAcquire` and `WgpuCtx::simulate_acquire`,
//!   which make the next acquire report a chosen surface result, so the
//!   runtime's recovery paths can be tested without a real surface failure.

#![forbid(unsafe_code)]

mod context;
mod error;
mod frame;
mod framebuffer;
mod gpu;
mod present;
mod settings;

pub use context::WgpuCtx;
pub use error::{AcquireError, SurfaceConfigurationError};
pub use frame::{Acquire, Frame, SkipReason};
pub use framebuffer::Framebuffer;
pub use gpu::{GpuError, GpuMessages, GpuState};
pub use present::Presenter;
#[cfg(feature = "capture")]
pub use present::capture::{CaptureImage, CaptureReadback, CaptureTarget};
pub use settings::{FeatureSettings, FramebufferSizing, PresentSettings};

#[cfg(feature = "diagnostics")]
pub use context::diagnostics::SimulatedAcquire;
