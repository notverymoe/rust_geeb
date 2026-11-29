# Milestone 5: device loss

**Question (draft):** does a lost device, whether GEEB or something outside caused it, produce exactly one fatal report on native and web, through the final device-creation path?

**Status:** not started. Added 2026-11-25, to take all device-loss work out of milestone 1, whose question is about surface loss. Everything below came from milestone 1 that day, including the `device.poll` guard, which only matters after a real loss. The DOM error hook and the web panic-hook check followed later the same day: a fatal report on web reaches the player through that hook, so it's tested here alongside the reports it carries.

**Builds on:** 1, 4. Milestone 4's hal path replaces device creation, so loss is tested against that.

**Dependencies:** none new. The DOM hook uses `web-sys`, already a dependency, though it may need more of its features.

## Done when (draft)

- The device-lost callback is registered on milestone 4's device path, and the `LoseDevice` ending reports exactly once. The `Destroyed` swallow logs a line. Record which error arrives first: the simulated message or `AcquireError::DeviceLost`.
- A memory-limit `Ending` with `for_device_loss` reaches the callback's `Unknown` branch, and the report comes from there. `for_resource_creation` is run too if nothing else has exercised the uncaptured handler for real by then.
- `chrome://gpucrash` and Firefox Nightly's "Terminate GPU Process" (about:support) each produce one report. Record whether Chrome blocks WebGPU for the site after a second crash.
- Every `device.poll` call in GEEB is skipped once `failed` is set, and the cart docs say polling after a loss panics.
- The AMD GPU reset (`cat /sys/kernel/debug/dri/<num>/amdgpu_gpu_recover` as root) is done once, produces one report and no `Device::poll` panic. It resets KWin and the browser too, so record how KWin recovers.
- *(From milestone 1, 2026-11-25.)* Without WebGPU, the start error reaches the page through GEEB's default DOM error hook. Messages that name the fix stay in "Later". Whether the element also appears alongside a cart's own `CartReport` is D4.
- *(From milestone 1, 2026-11-25.)* On web, a deliberate panic after startup is tried, to see whether the panic hook can show the message in the page. It's the only safety net for wgpu 30.0.2's `GPUInternalError` panic on web. One DOM writer serves both this and the error hook. With `panic = "abort"`, the hook should still run before the abort.

- *(From milestone 2, 2026-11-29.)* Whether `GpuError`, `SurfaceConfigurationError` and `AcquireError` merge is decided once recovery has a shape. They overlap (`DeviceLost` is in both `GpuError` and `AcquireError`), but the runtime only formats them and never matches on their variants, so merging pays only if recovery needs to.

## Known facts (wgpu 30.0.2, checked 2026-11-25)

- **The callback:**
  - On web, it's attached to the browser's one-shot `device.lost` promise, so a loss before registration still arrives. Reasons map to `Destroyed` or `Unknown`, with the browser's message.
  - On native, it fires from `lose()` (`Unknown`), or from `maintain` once an invalid device's queue drains (`Destroyed`). It never fires on drop.
- **After a loss, calls fail quietly.** Native entry points check the device first and return `DeviceError::Lost`, which wgpu drops before error scopes and the uncaptured handler. The WebGPU spec generates no errors from a lost device, and Firefox's glue treats a lost-device error there as unreachable. So a lost device never causes a second report through the uncaptured handler.
- **Two calls panic instead:**
  - `Device::poll`: a lost-device error isn't a `PollError`, so wgpu panics. On Vulkan, even `PollType::Poll` hits it after a real loss, because the fence read fails. `destroy()` leaves the fence readable, so `LoseDevice` can't show this.
  - `RenderBundleEncoder::finish` panics on any error.
- **wgpu-hal's `device_lost_panic` feature** turns every Vulkan loss into a panic. Keep it off.
- **Memory thresholds** (`InstanceDescriptor::memory_budget_thresholds`) are opt-in, native-only (D3D12 and Vulkan), and fixed when the instance is created. That means a `StartupDiagnostics` field, set before `WgpuCtx` is built. Expose `wgpu::MemoryBudgetThresholds` directly, or a GEEB-owned pair of `Option<u8>`s that survives wgpu's breaking releases.
- **To check on the first memory run:** the reported reason (probably `Unknown`); whether the check runs at submit or at poll; whether Vulkan needs `VK_EXT_memory_budget`; whether a new buffer counts towards usage before it's used; and whether the hal path honours the thresholds.
- **Don't** fill VRAM for real (NVIDIA refuses the allocation or spills to system RAM, so nothing is lost), or hang the GPU with a looping shader (it can freeze the desktop).
