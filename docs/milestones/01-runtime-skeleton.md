# Milestone 1: runtime skeleton

**Question:** does one code path survive async GPU setup and surface loss, on native and web?

**Status:** done (2026-11-20 to 2026-11-26). The answer is in the brief's "Measured results", and the runs are in `../adapter-diagnostics-notes.md`.

**Builds on:** nothing.

**Dependencies:** wgpu (no defaults; `std`, `wgsl`, `vulkan`, `webgpu`; Vulkan is the only native backend), winit (exact beta pin), `pollster` (native), and `wasm-bindgen`, `wasm-bindgen-futures` and `web-sys` (web). The `tracing` bridge goes in with winit. The web clock is `web-time`, already in the tree through winit.

## Done when

- [x] It builds and runs on native and web (Firefox first, then Chrome), setting up the web pipeline later milestones reuse. The Firefox version and `about:config` settings are recorded with the web reruns.
- [x] Startup follows the designed sequence: the GPU result arrives through the proxy on both platforms, and cart init runs only once the GPU is ready.
- [x] Device creation sits behind one function (`request_gpu`). Milestone 4's hal path slots in behind it.
- [x] The surface is destroyed and recreated, both normally and while the device request is still pending (`PendingSurface::Cycle` and `Destroy`, with a 2 s GPU request delay, on native, Firefox and Chrome, 2026-11-26). This is tested through the `diagnostics` feature rather than a debug key.
- [x] Every result of `get_current_texture` is handled in code: a lost or outdated surface is reconfigured, a timeout or occluded surface skips the frame, and a zero-size window is never configured. The diagnostic cart (`carts/diagnostics`) tests Timeout, Occluded, Outdated, Validation and a single Lost as steps in its Rust code (`../adapter-diagnostics-notes.md`), and repeated loss through its `LostTwice` ending.
- [x] The fallback tick keeps the cart running both with no surface and while a surface exists but no redraws arrive: a real hidden tab in Firefox and Chrome, and a real minimised KWin window on both the NVIDIA and AMD machines (2026-11-25 and 2026-11-26).
- [x] It requests the WebGPU spec default limits and logs the adapter's real limits.
- [x] The present is SDR only.

**Moved out:** the optional first wasm size, to milestone 8. Device-loss diagnostics, to milestone 5. On 2026-11-25, the default DOM error hook (the no-WebGPU start error shown in the page) and the web panic-hook check, also to milestone 5, since both write to the page through the same element. Each is in the receiving milestone's plan.
