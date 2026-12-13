# Device loss

**Checked:** 2026-11-25, against wgpu 30.0.2. **For:** B5.

## How wgpu behaves

- **The callback:** on web it hangs off the browser's one-shot `device.lost` promise, so a loss before registration still arrives. On native it fires from `lose()` (`Unknown`), or from `maintain` once an invalid device's queue drains (`Destroyed`). It never fires on drop.
- **After a loss, calls fail quietly.** wgpu drops `DeviceError::Lost` before error scopes and the uncaptured handler, so a loss never causes a second report.
- **Two calls panic instead:**
  - `Device::poll`, even with `PollType::Poll` after a real loss on Vulkan. GEEB must skip any poll once a fatal error is set (it doesn't poll yet), and the cart docs should say polling after a loss panics.
  - `RenderBundleEncoder::finish`, on any error.
- **Keep wgpu-hal's `device_lost_panic` feature off,** since it turns every Vulkan loss into a panic.
- **Memory thresholds** (`memory_budget_thresholds`) are opt-in, native only, and fixed at instance creation.
- **On web, an unknown error type panics.** Since 31.0.1, `GPUInternalError` becomes `Error::Internal` instead (checked 2026-12-12); 30.0.2 panicked on it. The panic hook is the only net for the rest.

## Testing a loss

- **`destroy()`** (the diagnostic cart's ending) can't show the poll panic, because the fence stays readable.
- **Chrome:** `chrome://gpucrash`. Note whether Chrome blocks WebGPU for the site after a second crash.
- **Firefox Nightly:** "Terminate GPU Process" in about:support.
- **AMD:** `cat /sys/kernel/debug/dri/<num>/amdgpu_gpu_recover` as root. It resets KWin and the browser too.
- **Don't:**
  - fill VRAM for real (NVIDIA refuses the allocation or spills to system RAM, so nothing is lost);
  - hang the GPU with a looping shader (it can freeze the desktop).
