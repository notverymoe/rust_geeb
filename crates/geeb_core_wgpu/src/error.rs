//! The errors from acquiring a frame and configuring a surface. `GpuError`
//! lives with the GPU request, in `gpu`.

use thiserror::Error;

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

    /// A pending resize rebuilt the surface's configuration, and found that
    /// the surface no longer offers a format GEEB can present to. The source
    /// says which.
    #[error("couldn't reconfigure the surface")]
    SurfaceConfigurationError(#[from] SurfaceConfigurationError),
}

/// Why GEEB couldn't build a configuration for a surface.
///
/// This covers GEEB's own choices only. If wgpu rejects a configuration GEEB
/// built, that goes to the device's uncaptured-error handler instead, which
/// is fatal.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SurfaceConfigurationError {
    /// The surface offers none of `Rgba8UnormSrgb`, `Bgra8UnormSrgb`,
    /// `Rgba8Unorm` and `Bgra8Unorm`. WebGPU guarantees the two plain ones,
    /// and practically every Vulkan surface offers at least one of the four.
    #[error("the surface offers no 8-bit RGBA or BGRA format")]
    NoValidConfig,
}
