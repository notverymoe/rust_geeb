//! [`WgpuCtx`]: the GPU and surface state the runtime drives.
//!
//! The public type and its queries are here. The rest is split by what it
//! handles:
//!
//! - `lifecycle`: the runtime's events (surfaces, the GPU, resizes);
//! - `acquire`: applying a pending resize, the readiness checks, and
//!   tracking a surface lost twice in a row;
//! - `slots`: the GPU's and the surface's separate lifecycles;
//! - `surface`: the surface objects and every transition of a configured
//!   surface, with what they're configured with in `surface/config`;
//! - `diagnostics`: simulated surface results, with the `diagnostics`
//!   feature.

use std::num::NonZeroU32;

use crate::{
    PresentSettings,
    gpu::{GpuState, create_instance},
    settings::{FeatureSettings, clamp_maximum_frame_latency_to_guaranteed_range},
};

mod acquire;
mod lifecycle;
mod slots;
mod surface;

#[cfg(feature = "diagnostics")]
pub(crate) mod diagnostics;

#[cfg(feature = "diagnostics")]
use diagnostics::SimulatedQueue;
use slots::{GpuSlot, SurfaceSlot};

pub(crate) use surface::aspect_clamp_max_dim;

/// Stands in for the `diagnostics` feature's queue of simulated surface
/// results. Without the feature nothing can be queued, so it's always empty
/// and takes no space.
#[cfg(not(feature = "diagnostics"))]
#[derive(Debug)]
struct SimulatedQueue;

#[cfg(not(feature = "diagnostics"))]
impl SimulatedQueue {
    /// Returns the empty stand-in. It matches the diagnostics queue's `new`,
    /// so `WgpuCtx::new` has one code path.
    const fn new() -> Self {
        Self
    }

    /// Returns `None`: without the `diagnostics` feature, every acquire uses
    /// the surface's own result.
    #[expect(clippy::unused_self, reason = "matches the diagnostics queue's signature, so `acquire` has one code path")]
    const fn take(&mut self) -> Option<wgpu::CurrentSurfaceTexture> {
        None
    }
}

/// The GPU and surface state for one window, driven by the runtime's events.
///
/// The GPU and the surface have independent lifetimes. A surface can exist
/// before the GPU does (while the GPU request is pending), and the GPU
/// outlives every surface. On Android, surfaces are destroyed and recreated
/// across suspend and resume while the device and its resources stay alive.
/// Each method corresponds to one runtime event, and the surface is
/// configured whenever the GPU is ready, a surface exists and the size is
/// non-zero, whichever of those happens last:
///
/// | Runtime event                    | Method                                         |
/// |----------------------------------|------------------------------------------------|
/// | A surface can be created         | [`surface_available`](Self::surface_available) |
/// | The GPU request finished         | [`gpu_arrived`](Self::gpu_arrived)             |
/// | The window was resized           | [`resized`](Self::resized)                     |
/// | The surface must be destroyed    | [`surface_destroyed`](Self::surface_destroyed) |
/// | The device was lost              | [`device_lost`](Self::device_lost)             |
/// | A frame is about to be presented | [`acquire`](Self::acquire)                     |
#[derive(Debug)]
pub struct WgpuCtx {
    /// The surface size as last reported by the runtime, or `None` if it's
    /// unknown or zero in either dimension.
    size: Option<(NonZeroU32, NonZeroU32)>,

    /// The cart's presentation settings, used whenever a surface is configured.
    settings: PresentSettings,

    /// The features the cart asked for, used when the device is requested.
    features: FeatureSettings,

    /// Whether a resize has arrived for the configured surface since it was
    /// last configured. [`resized`](Self::resized) sets it, and the next
    /// [`acquire`](Self::acquire) applies the size and clears it, so several
    /// resizes between two frames cost one reconfigure. Configuring a new
    /// surface clears it too, since that uses the current size anyway.
    surface_needs_reconfigure: bool,

    /// Whether the last acquire that reached the surface found it lost.
    /// This lives here rather than on the `Presentation` because it has to
    /// survive the surface being recreated: a second loss straight after
    /// recreating is [`AcquireError::SurfaceLostRepeatedly`](crate::AcquireError::SurfaceLostRepeatedly).
    was_lost: bool,

    /// Simulated results for the next acquires that reach the surface, used
    /// in order. Like `was_lost`, it lives here so queued results survive
    /// the surface being recreated, and wait for a surface to be configured.
    simulated: SimulatedQueue,

    // !! Do not reorder the following fields !! //

    // Fields drop in declaration order, so these three must stay in this order.
    // The surface goes before the device, because surface teardown after a
    // device loss can panic otherwise (wgpu #9277). Both go before the
    // instance, because Vulkan requires the instance to outlive its surfaces
    // and devices.
    /// The window's surface, if one exists.
    surface: SurfaceSlot,

    /// The GPU's lifecycle.
    gpu: GpuSlot,

    /// The instance every surface and GPU request is created from.
    instance: wgpu::Instance,
}

impl WgpuCtx {
    /// Creates the context with no surface and no GPU.
    ///
    /// `display` is the event loop's display handle, which the instance is
    /// created with. `settings` apply to every surface, and `features` to the
    /// device. Nothing is requested until the first surface is available.
    #[must_use]
    pub fn new(
        display: Box<dyn wgpu::wgt::WgpuHasDisplayHandle>,
        settings: PresentSettings,
        features: FeatureSettings,
    ) -> Self {
        let instance = create_instance(display);
        Self {
            instance,
            gpu: GpuSlot::Unrequested,
            surface_needs_reconfigure: false,
            was_lost: false,
            simulated: SimulatedQueue::new(),
            surface: SurfaceSlot::None,
            size: None,
            settings,
            features,
        }
    }
}

impl WgpuCtx {
    /// Returns whether a surface is configured at a non-zero size on a ready GPU.
    ///
    /// This predicts whether the next [`acquire`](Self::acquire) will produce a
    /// frame. The surface can still report a timeout, an occluded window or a
    /// lost surface at acquire time, so `true` isn't a guarantee.
    #[must_use]
    pub const fn can_present(&self) -> bool {
        self.size.is_some() && self.gpu.ready().is_some() && matches!(self.surface, SurfaceSlot::Configured(_))
    }

    /// Returns the GPU if it's ready.
    ///
    /// Returns `None` before the GPU has been requested, while the request is
    /// pending, and after the device was lost.
    #[must_use]
    pub const fn gpu(&self) -> Option<&GpuState> {
        self.gpu.ready()
    }

    /// Returns whether the GPU is ready, so [`gpu`](Self::gpu) returns `Some`.
    #[must_use]
    pub const fn has_gpu(&self) -> bool {
        self.gpu.ready().is_some()
    }

    /// Returns the swapchain's maximum frame latency, as the surface
    /// configuration uses it: [`PresentSettings::maximum_frame_latency`]
    /// clamped to 1 or 2.
    ///
    /// It's how many frames the swapchain is asked to queue ahead of the
    /// display. Not every presentation path keeps to it: XWayland queued two
    /// frames at a latency of 1. It has no effect on web.
    #[must_use]
    pub fn maximum_frame_latency(&self) -> u32 {
        clamp_maximum_frame_latency_to_guaranteed_range(self.settings.maximum_frame_latency)
    }
}
