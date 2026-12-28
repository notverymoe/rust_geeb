//! Creating the wgpu instance and requesting the GPU, and the callbacks the
//! device reports through.

use std::sync::Arc;

use thiserror::Error;

use crate::{SurfaceConfigurationError, settings::FeatureSettings};

/// An error from requesting the GPU, creating a surface, or using a lost device.
#[derive(Debug, Error)]
pub enum GpuError {
    /// No adapter could be found that supports the requested backends and
    /// is compatible with the surface.
    #[error("couldn't find a suitable GPU adapter")]
    RequestAdapterError(#[from] wgpu::RequestAdapterError),

    /// The adapter was found, but opening a device on it failed, for
    /// example because it doesn't support the requested limits, or a feature
    /// the cart requires.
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
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::BROWSER_WEBGPU,
        flags: wgpu::InstanceFlags::default(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: display.into(),
    })
}

/// Requests a GPU that can present to `surface`.
///
/// The adapter request starts as soon as this is called, while `surface` is
/// borrowed. The returned future borrows nothing (it captures no lifetimes),
/// so it can be spawned on a single-threaded executor. When driven to
/// completion, it waits for the adapter and then opens a device with the
/// WebGPU specification's default limits.
///
/// The device gets every one of `features`' required features, and whichever of
/// its optional ones the adapter has. Asking a device for a feature its adapter
/// lacks fails the whole request, so the optional ones are checked first.
///
/// A high-performance adapter is preferred, but any adapter that can present
/// to the surface is accepted. That includes a software adapter, when
/// it's the only one available. A software adapter works, but it's far
/// too slow for most games, so a cart that runs unexpectedly slowly may
/// be on one.
///
/// This is the one place a device is opened. Opening it differently, as
/// HDR metadata support will need, happens here, without changing the
/// startup sequence.
///
/// # Errors
///
/// The future resolves to [`GpuError::RequestAdapterError`] if no compatible
/// adapter is available, or [`GpuError::RequestDeviceError`] if the device
/// can't be opened, such as when the adapter lacks a required feature.
pub(crate) fn request_gpu(
    instance: &wgpu::Instance,
    surface: &wgpu::Surface<'_>,
    features: &FeatureSettings,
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

    let required_features = features.required;
    let optional_features = features.optional;

    async move {
        let adapter = adapter.await?;
        let required_features = (required_features | (optional_features & adapter.features().features_webgpu)).into();

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("GEEB WGPU Device"),
                required_limits: wgpu::Limits::defaults(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::Off,
                required_features,
                experimental_features: wgpu::ExperimentalFeatures::default(),
                default_queue: wgpu::QueueDescriptor { label: Some("GEEB WGPU Queue") },
            })
            .await?;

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
    device: wgpu::Device,
    /// The queue command buffers are submitted to.
    queue: wgpu::Queue,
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

impl GpuState {
    /// Installs `messages` as the device's callbacks.
    ///
    /// `on_error` becomes the handler for uncaptured errors, and `on_lost`
    /// the device-lost callback, filtered so it only hears about unexpected
    /// losses. A device destroyed deliberately, at shutdown or when it's
    /// replaced, isn't reported.
    pub(crate) fn install_callbacks(&self, messages: GpuMessages) {
        let GpuMessages { on_error, on_lost } = messages;
        self.device.on_uncaptured_error(on_error);
        self.device.set_device_lost_callback(move |reason, message| {
            match reason {
                wgpu::DeviceLostReason::Unknown => on_lost(message),
                wgpu::DeviceLostReason::Destroyed => {
                    // Ignore, normal shutdown / reacquire
                }
            }
        });
    }
}

/// The callbacks a device reports through, installed by
/// [`WgpuCtx::gpu_arrived`](crate::WgpuCtx::gpu_arrived).
///
/// wgpu can call both from any thread, and possibly while the runtime is in
/// the middle of a wgpu call, so they should only pass the message on to the
/// runtime, for it to act on between events.
pub struct GpuMessages {
    /// Called with each uncaptured error, such as a validation error from a
    /// call made without an error scope. It's called once for every error.
    pub on_error: Arc<dyn wgpu::UncapturedErrorHandler>,

    /// Called with wgpu's message if the device is lost unexpectedly. It isn't
    /// called when the device is destroyed deliberately.
    pub on_lost: Box<dyn Fn(String) + Send + 'static>,
}
