# wgpu

**Pinned:** 30.0.2, checked 2026-11-25. Never go back to 30.0.0: on Vulkan outside Windows, it raises a validation error every frame (#9855), and on web it panics when `requestAdapter()` returns null. Majors arrive every 3–4 months, and the MSRV policy is at most "stable − 3".

**Features:** no defaults (they include `gles` and `metal`, neither wanted); `std`, `wgsl`, `vulkan`, `webgpu`. Vulkan is the only native backend. On wasm, only `webgpu` and `wgsl`, which keeps wgpu-core and naga out of the build. On Windows, wgpu-hal still uses DXGI to read HDR display info, so part of the `windows` bindings stays in the build; only the D3D12 backend and DXC go.

## API facts GEEB depends on

- **The instance is created with `InstanceDescriptor::new_with_display_handle(Box::new(event_loop.owned_display_handle()))`.** v29 removed `default()`.
- **`get_current_texture()` returns `CurrentSurfaceTexture`:** `Success`, `Suboptimal`, `Timeout`, `Occluded`, `Outdated`, `Lost` and `Validation`. `Validation` is only reported when an error scope or the uncaptured handler catches it, so in GEEB it's fatal. On Android, `Suboptimal` arrives every frame in landscape; see `android.md`.
- **Write `@interpolate(flat)` on integer varyings.** Since v30, naga no longer adds it, and shaders without it fail.
- **Other v29/v30 changes:** `bind_group_layouts` and `VertexState::buffers` take `Option`s; depth state fields are `Option`; `max_inter_stage_shader_components` became `max_inter_stage_shader_variables`.
- **`queue.write_buffer` and `write_texture` are staged until the next submit.** Each call allocates its own staging buffer, which is freed once that submission completes. An empty `submit([])` still flushes them, which is why GEEB submits after every callback (or batch of events), even when nothing was recorded.
- **`InstanceFlags::STRICT_WEBGPU_COMPLIANCE`** limits native to WebGPU's feature set. It's worth having in debug builds.
- **Surface format order** (milestone 2a, 2026-11-27, from wgpu 30.0.2's source):
  - Vulkan keeps the driver's order.
  - The WebGPU backend lists the browser's preferred canvas format first, then the other 8-bit format, then `Rgba16Float` where Chrome's probe passes.
  - Canvases offer no `*Srgb` formats. GEEB's choice is `select_format` in `geeb_wgpu`.
- **Pipeline-overridable constants** are set through `PipelineCompilationOptions::constants`, a `&[(&str, f64)]`. The present sets its `u32` `TARGET_ENCODING` override that way, once per pipeline.
- **Filtering on a single-mip texture** (milestone 2a):
  - `textureSample` with mag `Nearest` and min `Linear` chooses by scale: nearest when magnifying, which is pixel-exact at integer scales because samples land at (k + 0.5) / s texels, and linear when minifying.
  - `textureSampleLevel(…, 0.0)` always uses the mag filter, so it can't get that switch.
- **`Texture::destroy()`** (milestone 2a):
  - Work already submitted is safe: wgpu frees the texture once the GPU is done with it.
  - An encoder still holding unsubmitted work that uses the texture fails validation at submit, which is fatal in GEEB. The present destroys the old framebuffer only in `Presenter::prepare`, before any encoder for the run exists.
- **`TextureView::texture()`** returns the view's texture, so a cart given only the framebuffer's view can still copy into it.
- **Device loss:** see `milestones/05-device-loss.md`.

## Colour spaces and HDR

- **v30 API:** `SurfaceConfiguration::color_space`, and `SurfaceCapabilities::format_capabilities`, which lists the colour spaces for each format. `Auto` never picks HDR, and an explicit value must be in the advertised set. wgpu doesn't tonemap, gamut-map or write HDR metadata.
- **`display_hdr_info` is all `None` on Linux, Wayland and Android.** That means unknown, not SDR. It's only filled on Windows (through DXGI, even on Vulkan) and on the web.
- **Support:** Vulkan offers `ExtendedSrgbLinear`, `Bt2100Pq`, `DisplayP3` and HLG, depending on the driver. WebGPU offers `ExtendedSrgb` and the P3 spaces, but not scRGB or PQ, and Firefox has no HDR canvas at all.
- **Details:** `hdr.md`.

## Known problems

- **Surface textures must be dropped before reconfiguring or dropping the surface** (#9277). Otherwise teardown after a loss can panic. `Frame<'a>` makes this a compile-time property in GEEB.
- **On web, `Error::from_js` panics on anything except validation and out-of-memory errors,** including `GPUInternalError` (a shader the browser fails to translate). It's fixed on trunk but not in 30.0.2, so the web panic hook is the safety net.
- **Acquire pacing has regressed between versions.** A CPU fence wait fixed Fifo stutter on Windows (#8420), then worsened AMD Immediate latency (#9559). Expect frame-timing numbers to move between wgpu versions.
- **NVIDIA on Wayland:** apps hang after the first frame on 580 drivers older than 580.82.07, and NVIDIA doesn't implement `FIFO_LATEST_READY` there.
- **Wayland Fifo can block for a long time** when the compositor isn't painting (screen locked, outputs off). The loop has to survive long blocks in acquire and present.
- **There's no present-timing API.** `VK_EXT_present_timing` exists in Mesa 26.1+ and NVIDIA 595+, but wgpu doesn't expose it. Track it upstream.

## Plans that depend on wgpu

- **Milestone 3:** stay on Fifo. Add a hidden `GEEB_PRESENT_MODE=mailbox` override, for diagnosing NVIDIA on Wayland.
- **Milestone 4:** device creation moves to the wgpu-hal path for `VK_EXT_hdr_metadata`. See `hdr-platform-crates.md`.
