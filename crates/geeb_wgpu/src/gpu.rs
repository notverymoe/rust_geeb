//! Creating the wgpu instance and requesting the GPU.

use thiserror::Error;

use crate::surface::SurfaceConfigurationError;

/// An error from requesting the GPU, creating a surface, or using a lost device.
#[derive(Debug, Error)]
pub enum GpuError {

    /// No adapter could be found that supports the requested backends and
    /// is compatible with the surface.
    #[error("couldn't find a suitable GPU adapter")]
    RequestAdapterError(#[from] wgpu::RequestAdapterError),

    /// The adapter was found, but opening a device on it failed, for
    /// example because it doesn't support the requested limits.
    #[error("couldn't create a suitable GPU device")]
    RequestDeviceError(#[from] wgpu::RequestDeviceError),

    /// The device was lost, so no further GPU work is possible. The string
    /// is the message wgpu reported with the loss.
    #[error("gpu device was lost: {0}")]
    DeviceLost(String),
    
    /// Creating a surface from the window target failed.
    #[error("error creating surface")]
    CreateSurfaceError(#[from] wgpu::CreateSurfaceError),

    /// GEEB couldn't build a configuration for a new surface, because it
    /// offers no format GEEB can present to. The source says which.
    #[error("error finding configuration for surface")]
    SurfaceConfigurationError(#[from] SurfaceConfigurationError),
}

/// Creates the wgpu instance that every surface and GPU request is made from.
///
/// Only the Vulkan and browser WebGPU backends are enabled, so native
/// platforms always use Vulkan. The instance uses wgpu's default flags,
/// which follow the build configuration. `display` is the event loop's
/// display handle, which wgpu needs on platforms where surfaces share a
/// display connection.
#[must_use]
pub(crate) fn create_instance(display: Box<dyn wgpu::wgt::WgpuHasDisplayHandle>) -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor{
        backends: wgpu::Backends::VULKAN | wgpu::Backends::BROWSER_WEBGPU,
        flags: wgpu::InstanceFlags::default(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: display.into()
    })
}

/// Requests a GPU that can present to `surface`.
///
/// The adapter request starts as soon as this is called, while `surface` is
/// borrowed. The returned future borrows nothing (it captures no lifetimes),
/// so it can be spawned on a single-threaded executor. When driven to
/// completion, it waits for the adapter and then opens a device with the
/// WebGPU specification's default limits and no optional features.
///
/// A high-performance adapter is preferred, but any adapter that can present
/// to the surface is accepted. That includes a software adapter, such as
/// lavapipe or a browser's fallback adapter, when it's the only one
/// available. A software adapter works, but it's far too slow for most
/// games, so a cart that runs unexpectedly slowly may be on one.
///
/// This is the one place a device is opened. Opening it differently, as
/// HDR metadata support will need, happens here, without changing the
/// startup sequence.
///
/// # Errors
///
/// The future resolves to [`GpuError::RequestAdapterError`] if no compatible
/// adapter is available, or [`GpuError::RequestDeviceError`] if the device
/// can't be opened.
pub(crate) fn request_gpu(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
) -> impl Future<Output = Result<GpuState, GpuError>> + use<> {

    // Starts the adapter request while the surface is borrowed. The future
    // wgpu returns doesn't hold that borrow. If we put it in the await block
    // it will borrow for the surface/instance  for the full length of it.
    let adapter = instance.request_adapter(&wgpu::RequestAdapterOptionsBase { 
        power_preference: wgpu::PowerPreference::HighPerformance, 
        force_fallback_adapter: false, 
        compatible_surface: Some(surface), 
        apply_limit_buckets: false,
    });

    async {
        let adapter = adapter.await?;

        let (device, queue) = adapter.request_device(&wgpu::DeviceDescriptor{
            label: Some("GEEB WGPU Device"),
            required_limits: wgpu::Limits::defaults(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
            required_features: wgpu::Features::empty(),
            experimental_features: wgpu::ExperimentalFeatures::default(),
        }).await?;
        
        Ok(GpuState { adapter, device, queue })
    }

}

/// The adapter, device and queue that make up a ready GPU.
///
/// A `GpuState` is produced by the GPU request that
/// [`WgpuCtx::surface_available`](crate::WgpuCtx::surface_available)
/// returns, and handed back to
/// [`WgpuCtx::gpu_arrived`](crate::WgpuCtx::gpu_arrived) once the request
/// completes. Its parts are read through accessors. wgpu's handles are
/// cheap to clone if an owned one is needed.
#[derive(Debug)]
pub struct GpuState {
    /// The adapter the device was opened on, kept so surfaces can query
    /// their capabilities against it.
    adapter: wgpu::Adapter,
    /// The device every GPU resource is created on.
    device:  wgpu::Device,
    /// The queue command buffers are submitted to.
    queue:   wgpu::Queue,

}

impl GpuState {

    /// Returns the adapter the device was opened on.
    #[must_use]
    pub const fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }
    
    /// Returns the device every GPU resource is created on.
    #[must_use]
    pub const fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Returns the queue command buffers are submitted to.
    #[must_use]
    pub const fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

}