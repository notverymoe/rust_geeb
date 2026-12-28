# Adapters

**Measured:** 2026-11-23 to 2026-11-26, by the diagnostic cart, on both machines.

## Machines

- **NVIDIA (dev):** RTX 2070 SUPER, driver 615.78.08, KWin on Wayland, 60 Hz.
- **AMD (test):** RX 7800 XT on RADV, Mesa 26.2.7, KWin on Wayland. 2560×1440 at 240 Hz, plus a 1920×1080 output at 144 Hz.
- **Browsers:** Firefox Nightly 163 and Chrome 158.

## Limits and features

- **The request was the WebGPU defaults,** with no features. It asks for texture compression since, and which others are widely available is in [gpu-features.md](gpu-features.md). Every adapter, Chrome's software fallback included, meets them.
- **Native is hardware; web is policy:**
  - Chrome reports a tier: 4 bind groups, 30 vertex attributes, 28 inter-stage variables.
  - Firefox passes the hardware through, capped at 64 per stage and 2 GiB buffers.
  - Chrome's tier is a realistic ceiling for raising the defaults.
- **`max_texture_dimension_2d`:** 32768 on NVIDIA, 16384 on AMD; Chrome 16384, Firefox 32767. It also caps the surface.
- **`max_immediate_size`:** 256 on native, 0 on web and at the defaults.
- **Workgroup storage:** 16 KiB at the defaults, enough for 4096 `u32` histogram bins.
- **Both browsers offer the same 13 features:** BC compression, timestamps, `shader-f16`, `float32-filterable` and `-blendable`, and others. No subgroups on either. Chrome's software fallback differs (ETC2 and ASTC, no f16), so features can't be assumed per browser.
- **Desktop hardware has BC, and no ETC2 or ASTC.**

## Identity

- **The web hides the GPU:** the name is empty, and vendor and device are 0.
- **`device_type` on web:** `Other` means hardware; `Cpu` means the browser's fallback adapter.
- **Subgroup sizes:** NVIDIA 32; RADV 32–64; Firefox reports 4–128 (effectively unknown).
- **`transient_saves_memory`** is false on desktop, and expected true on Android's tilers.

## Loop behaviour seen

- **Minimised (Wayland):** frame callbacks stop and the fallback tick takes over. Nothing blocked on either GPU, because GEEB never reaches acquire while callbacks are held.
- **Covered:** frame callbacks continue, so the cart draws while covered.
- **On web,** a failed acquire costs a refresh, because the retry waits for the next animation frame.
- **After a fallback tick,** Firefox draws at once and Chrome waits for the next vsync.
- **No `dt` misses** across 8,600+ soak runs.
- **A surface recreated during a pending GPU request** (keep, cycle, destroy) started correctly everywhere, which covers Android's launch race.
