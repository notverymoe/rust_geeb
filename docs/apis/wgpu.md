# wgpu

**Pinned:** 30.0.2 (checked 2026-11-25). Never 30.0.0: it raises a validation error every frame on non-Windows Vulkan, and panics on web when there's no adapter. A new major arrives every 3–4 months.

**Features:** no defaults. `std`, `wgsl`, `vulkan`, `webgpu`. Wasm builds only `webgpu` and `wgsl`, so wgpu-core and naga stay out. On Windows, the DXGI part of the `windows` crate stays, for HDR display info.

## API facts

- **Instance:** `InstanceDescriptor::new_with_display_handle(Box::new(event_loop.owned_display_handle()))`.
- **`get_current_texture()`** returns `Success`, `Suboptimal`, `Timeout`, `Occluded`, `Outdated`, `Lost` or `Validation`. `Validation` only arrives through an error scope or the uncaptured handler.
- **Write `@interpolate(flat)`** on integer varyings.
- **`write_buffer` and `write_texture`** stage until the next submit, and an empty `submit([])` flushes them.
- **`desired_maximum_frame_latency`** is clamped by wgpu-core to the backend's range (checked 2026-12-03, 30.0.2): DX12 1–16; Metal 1–2 (2 only before macOS 10.13.2); GLES 2 only; Vulkan the driver's `minImageCount − 1` to `maxImageCount − 1`, so a driver with a minimum of 3 images never goes below 2. WebGPU has no such setting: the web backend ignores it and the browser picks its own depth.
- **`STRICT_WEBGPU_COMPLIANCE`** limits native to WebGPU's features (worth having in debug builds).
- **Surface format order:** Vulkan keeps the driver's. On web, the preferred canvas format comes first, then the other 8-bit format, then `Rgba16Float`. Canvases offer no `*Srgb` formats.
- **Pipeline-overridable constants** are set through `PipelineCompilationOptions::constants`, a `&[(&str, f64)]`.
- **Filtering on one mip level:** `textureSample` with mag `Nearest` and min `Linear` picks by scale. `textureSampleLevel(…, 0.0)` always uses mag.
- **`Texture::destroy()`:** submitted work is safe, but unsubmitted work that uses the texture fails validation at submit.
- **`TextureView::texture()`** gives back the view's texture.
- **Device and adapter:** `Device::limits()` and `features()` echo the request. Only `Adapter::*` shows the hardware.
- **Push constants:** `max_immediate_size` is 0 at the default limits.

## Colour spaces

- `SurfaceConfiguration::color_space`, with `SurfaceCapabilities::format_capabilities` listing spaces per format. `Auto` never picks HDR.
- **No tonemapping, gamut mapping or HDR metadata.** An unsafe crate sends metadata through wgpu-hal ([hdr.md](../notes/hdr.md)).
- **`display_hdr_info`** is all `None` on Linux, Wayland and Android, which means unknown, not SDR. It's filled on Windows and the web.
- **Vulkan offers** `ExtendedSrgbLinear`, `Bt2100Pq`, `DisplayP3` and HLG, by driver. **WebGPU offers** `ExtendedSrgb` and P3; Firefox has no HDR canvas.

## Known problems

- **Drop surface textures before reconfiguring or dropping the surface** (#9277).
- **On web, `Error::from_js` panics** on anything but validation and out-of-memory errors (`GPUInternalError`, say). It's fixed on trunk; the panic hook is the net.
- **Acquire pacing moves between versions:** a CPU fence fixed Windows Fifo stutter (#8420), then worsened AMD Immediate latency (#9559).
- **NVIDIA on Wayland:** a hang after the first frame before 580.82.07, and no `FIFO_LATEST_READY`.
- **Wayland Fifo can block for a long time** when the compositor isn't painting.
- **No present-timing API.** `VK_EXT_present_timing` (Mesa 26.1+, NVIDIA 595+) isn't exposed. Tracked upstream.
