//! Presentation settings supplied by the cart.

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
        Self { 
            maximum_frame_latency: 2
        }
    }

}
