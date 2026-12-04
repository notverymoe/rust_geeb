//! Presentation settings supplied by the cart.

use std::num::NonZeroU32;

/// How big the virtual framebuffer is, and how the present scales it onto
/// the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FramebufferSizing {
    /// A fixed size, whatever the window's. The present scales it by the
    /// largest whole number that fits, letterboxed, with nearest filtering;
    /// on a surface smaller than the framebuffer, it falls back to a
    /// bilinear downscale.
    Fixed {
        /// The width in texels.
        width: NonZeroU32,
        /// The height in texels.
        height: NonZeroU32,
    },

    /// Follows the surface: `render_scale` times the surface's size in
    /// physical pixels, rounded, so its aspect always matches the window's.
    /// The present fills the surface with it, bilinearly filtered.
    ///
    /// The size is at least 1×1, and is scaled down, both axes together, to
    /// fit the device's `max_texture_dimension_2d`. A `render_scale` that
    /// isn't a positive, finite number counts as 1.
    Window {
        /// The framebuffer's size as a multiple of the surface's.
        render_scale: f32,
    },
}

impl Default for FramebufferSizing {
    /// A fixed 640×360, which scales by whole numbers to 720p, 1080p, 1440p
    /// and 2160p.
    fn default() -> Self {
        Self::Fixed { width: NonZeroU32::new(640).unwrap(), height: NonZeroU32::new(360).unwrap() }
    }
}

impl FramebufferSizing {
    /// Returns whether the present scales by whole numbers with nearest
    /// filtering, rather than filling the surface bilinearly.
    pub(crate) const fn is_integer_scaled(self) -> bool {
        matches!(self, Self::Fixed { .. })
    }
}

/// Settings that control how GEEB presents to the window's surface.
///
/// The present is SDR only, and the present mode is Fifo (vsync). Fields
/// arrive with the features that use them.
#[derive(Debug, Clone, PartialEq)]
pub struct PresentSettings {
    /// How many frames the swapchain may queue ahead of the display: wgpu's
    /// `desired_maximum_frame_latency`. It's clamped to 1 or 2, and defaults
    /// to 2.
    ///
    /// At 1, a frame reaches the display a refresh sooner, but any frame that
    /// takes longer than a refresh misses it. At 2, the queue absorbs an
    /// occasional slow frame, at the cost of that extra refresh of latency.
    /// Either way, once a slow frame has drained the queue, the frames that
    /// refill it arrive in a catch-up burst, at most this many frames long.
    ///
    /// It has no effect on web, where the browser paces presents.
    pub maximum_frame_latency: u32,
}

impl Default for PresentSettings {
    fn default() -> Self {
        Self { maximum_frame_latency: 2 }
    }
}

/// Returns `maximum_frame_latency` clamped to 1 or 2, the range GEEB
/// supports for [`PresentSettings::maximum_frame_latency`].
///
/// At 0 the swapchain couldn't queue a frame at all. At 3 or more, each
/// frame shows a refresh later and the catch-up burst after a slow frame
/// grows longer, for throughput GEEB has no use for: it aims for steady
/// pacing, not frames in flight.
///
/// The backend can still narrow the result. wgpu treats it as a hint, and on
/// Vulkan the swapchain asks for one more image than this, within the counts
/// the driver offers.
///
/// The surface configuration and
/// [`WgpuCtx::maximum_frame_latency`](crate::WgpuCtx::maximum_frame_latency)
/// both call this, so the latency reported is always the one requested.
pub(crate) fn clamp_maximum_frame_latency_to_guaranteed_range(maximum_frame_latency: u32) -> u32 {
    maximum_frame_latency.clamp(1, 2)
}
