//! What the runtime gets back when it acquires a frame.

use thiserror::Error;

use crate::{gpu::GpuState, present::PresentTarget};

/// Why nothing can be presented this frame.
///
/// The reason tells the runtime whether to try again straight away. Only
/// [`Timeout`](Self::Timeout) is worth retrying immediately. The others either
/// wait for an event that changes the state, such as a resize or the GPU
/// arriving, or would just fail the same way again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// No configured surface, no ready GPU, or a zero size. The surface
    /// wasn't touched.
    NotReady,

    /// No surface texture became available in time. The next acquire will
    /// probably succeed. On native, the acquire has already blocked for the
    /// whole timeout before reporting this, so retrying straight away doesn't
    /// spin.
    Timeout,

    /// The window is hidden, so there's nothing to present to.
    Occluded,

    /// Still outdated after one reconfigure.
    Outdated,

    /// Acquiring the texture failed surface validation.
    ///
    /// A real validation failure also reaches the uncaptured-error handler,
    /// which treats it as fatal, so in practice only a simulated result from
    /// the `diagnostics` feature is handled as a skip.
    Validation,
}


/// The result of trying to acquire this frame's surface texture.
#[derive(Debug)]
pub enum Acquire<'a> {
    /// Nothing can be presented this frame, for the given reason.
    Skip(SkipReason),

    /// The surface was lost and has to be recreated. The runtime should
    /// build a new target from its window and pass it to
    /// [`WgpuCtx::surface_available`](crate::WgpuCtx::surface_available),
    /// which drops the lost surface first.
    ///
    /// A lost surface can also be the first sign that the whole device was
    /// lost, arriving before the device-lost callback's message has reached
    /// the runtime. Handle any pending device-lost message before recreating
    /// the surface. Otherwise the recreated surface is lost again, and the
    /// loss is reported as [`AcquireError::SurfaceLostRepeatedly`] instead of
    /// [`AcquireError::DeviceLost`].
    SurfaceLost,

    /// A texture was acquired and can be rendered into and presented.
    Frame(Frame<'a>),
}

/// An error that stops frames from being acquired again.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AcquireError {
    /// Two acquires in a row reported the surface as lost, with the surface
    /// recreated in between. This usually means the window itself has gone,
    /// so recreating the surface again would loop.
    #[error("surface was lost consecutively without config change")]
    SurfaceLostRepeatedly,

    /// The device was lost, so nothing more can be rendered. The string is
    /// the message wgpu reported with the loss.
    #[error("gpu device was lost: {0}")]
    DeviceLost(String),
}

/// A surface texture to render into this frame, with the GPU to render it with.
///
/// A frame borrows its [`WgpuCtx`](crate::WgpuCtx) mutably, so the surface
/// can't be resized, reconfigured or dropped while a texture from it is
/// still alive. Surface textures must be released before their surface is
/// reconfigured or dropped (wgpu #9277). The texture can't be moved out of
/// the frame: the frame either presents it with [`present`](Self::present)
/// or discards it when dropped, and both end the borrow.
#[derive(Debug)]
pub struct Frame<'a> {
    /// The texture acquired from the surface.
    texture: wgpu::SurfaceTexture,

    /// The GPU the surface is configured on.
    gpu: &'a GpuState,

    /// How the present writes to this texture: the view format, and who
    /// encodes. Its surface's configuration chose it.
    present_target: PresentTarget,
}

impl Frame<'_> {

    /// Presents the frame's texture on its surface.
    ///
    /// Submit the work that renders into the texture before calling this. If
    /// nothing was submitted, wgpu clears the texture before presenting it.
    ///
    /// On Wayland, presenting commits the surface, so the runtime must call the
    /// window's `pre_present_notify` immediately before this for redraws to be
    /// paced by the compositor's frame callbacks. This crate has no window, so
    /// it can't do that itself.
    pub fn present(self) {
        let Frame{ texture, gpu, present_target: _ } = self;
        gpu.queue().present(texture);
    }

    /// Returns the GPU the surface is configured on.
    #[must_use]
    pub const fn gpu(&self) -> &GpuState {
        self.gpu
    }

    /// Returns the adapter the device was opened on.
    #[must_use]
    pub const fn adapter(&self) -> &wgpu::Adapter {
        self.gpu.adapter()
    }

    /// Returns the device to create this frame's GPU resources on.
    #[must_use]
    pub const fn device(&self) -> &wgpu::Device {
        self.gpu.device()
    }

    /// Returns the queue to submit this frame's command buffers to.
    #[must_use]
    pub const fn queue(&self) -> &wgpu::Queue {
        self.gpu.queue()
    }

}

impl<'a> Frame<'a> {

    /// Wraps a texture acquired from the surface, with the GPU it was acquired
    /// on and the surface's present target.
    ///
    /// Only the context creates frames, so every frame comes from the surface
    /// that's currently configured.
    #[must_use]
    pub(crate) const fn new(
        texture: wgpu::SurfaceTexture,
        gpu: &'a GpuState,
        present_target: PresentTarget,
    ) -> Self {
        Self{ texture, gpu, present_target }
    }

    /// Creates a view of the frame's texture in the present target's format,
    /// for the present pass to render into.
    #[must_use]
    pub(crate) fn create_view(&self) -> wgpu::TextureView{
        self.texture.texture.create_view(&wgpu::TextureViewDescriptor{
            format: Some(self.present_target.format),
            ..wgpu::TextureViewDescriptor::default()
        })
    }

    /// Returns how the present writes to this frame's texture.
    #[must_use]
    pub(crate) const fn present_target(&self) -> PresentTarget {
        self.present_target
    }

}