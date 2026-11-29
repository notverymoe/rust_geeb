# Web: browsers and storage

Researched 2026-11-20/21. Re-check browser support with each release.

## WebGPU support

- **Firefox:**
  - On Linux, WebGPU is **Nightly only**. In Beta or stable it needs `dom.webgpu.enabled`, and blocklisted GPUs also need `gfx.webgpu.ignore-blocklist` (about:support's WebGPU section shows why a GPU is blocked).
  - It's on by default on Windows since 141 and on macOS since 145–147. On Android it needs Beta or Nightly plus the blocklist pref.
  - At the time of checking: stable 160.0.1, Nightly 162.
  - Treat Linux players on stable as having no WebGPU.
- **Chrome:**
  - On by default on Windows, macOS and ChromeOS, and on Android 12+.
  - On Linux: Intel Gen12+ since 144, and NVIDIA on Wayland with driver 535.183.01+ since 147.
  - **AMD on Linux still needs flags:** `--enable-unsafe-webgpu --ozone-platform=x11 --use-angle=vulkan --enable-features=Vulkan,VulkanFromANGLE`. That affects the AMD machine.
  - **`--enable-unsafe-webgpu` alone isn't enough, and fails quietly** (milestone 1, 2026-11-26). It turns WebGPU on, but without Vulkan enabled Chrome hands out its software fallback adapter (SwiftShader, a CPU Vulkan implementation). That renders correctly, only slowly and unevenly, so it looks like the GPU is working. The tell is the adapter: wgpu reports `device_type: Cpu`, which the diagnostic cart logs. *(Unverified: `chrome://gpu` should also show it, under its Dawn section.)*
- **HDR on web: none.** Firefox accepts no `rgba16float` canvas and has no canvas `colorSpace`, and wgpu's WebGPU backend offers no scRGB.
- **The canvas:** use `getPreferredCanvasFormat()` (`bgra8unorm` on desktop, `rgba8unorm` on Android) with `alphaMode: "opaque"`. Canvases offer no sRGB formats, so GEEB's present shader encodes.
- **Firefox can report a wrong canvas size for one event** (milestone 2b, 2026-11-29). On a zoom reset it reported 1972×1047, larger than the screen, then corrected itself in the next event, with nothing visible. Resizes apply at the next acquire, so if the correction arrives first, the odd size is never configured. Watch for it outside the clamp test; if it ever causes a visible glitch, it's Firefox's.
- **Chrome shifts some page colours by one code** (milestone 2a, 2026-11-28, Linux, KWin, Spectacle). A plain `#808080` page reads 127 in Chrome. Firefox and native read 128. The likely cause is Chrome colour-managing everything it composites. When checking GEEB's output in a Chrome screenshot, compare it with a plain DOM colour on the same machine rather than with the exact value.
- **Optional features** (timestamp queries, `float32-filterable`, `shader-f16`, subgroups) vary by browser, OS and GPU, so detect each one. Firefox has no subgroups.
- **Stay on core WebGPU,** not compatibility mode. GEEB needs compute and storage.

## Logging

- **GEEB's log level** comes from the page URL's `geeb_log` query parameter (`?geeb_log=trace`), as it comes from `GEEB_LOG` on native.
- **Chrome hides `TRACE` and `DEBUG` by default** (2026-11-29). GEEB's logger sends both to `console.debug`, which Chrome's console only shows when its level filter includes Verbose. Turn Verbose on alongside `?geeb_log=trace` or `debug`, or the extra lines look missing.

## Timing and activation

- **Clock precision:** `performance.now()` is quantised to 1 ms in Firefox and 100 µs in Chrome, and is finer when cross-origin isolated (measured: 20 µs in Firefox). Firefox is the worst case for milestone 3.
- **The document timeline** (`document.timeline.currentTime`, measured 2026-11-30): inside a `requestAnimationFrame` callback it equals the callback's timestamp, in both browsers. It's the frame's vsync-aligned time, so it counts refreshes and shows no catch-up bursts; it's fixed for the whole frame and stale outside one. Firefox rounds it to 1 ms even when isolated. At the callback it runs behind `performance.now()` by about 12 ms in Firefox and 0.3 ms in Chrome, at 60 Hz. GEEB's redraw `dt` comes from it (milestone 3's D10).
- **Hidden tabs** pause `requestAnimationFrame` and throttle timers to about once a second.
- **User activation** is time-based: 5 s in Chrome, and Firefox's `dom.user_activation.transient.timeout` defaults to 5000 ms. Key presses, clicks and touches count everywhere.
  - **Gamepads:** Chrome counts a button pressed past 75%, seen when the page polls `getGamepads()`; Firefox doesn't (bugs 1679817, 1740573). So a player with only a pad can't unlock audio or fullscreen in Firefox.
  - GEEB's "click or press a key to start" gate stays. A firm pad press also passes it in Chrome.
- **Workers:** Chrome's `mapSync` in workers is experimental and Chrome-only. Keep decoding on the main thread (milestone 9). SharedArrayBuffer and wasm threads need cross-origin isolation (COOP `same-origin` plus COEP), which also sharpens the clock (unverified).

## Saves (milestone 7)

- **Quota:** `localStorage` holds about 5 MiB per origin, counted in UTF-16 units in Chrome (unverified for Firefox). Exceeding it throws a `DOMException` named `QuotaExceededError`. Check `name`, not the class.
- **Encoding:** base64 (1.33 units per byte). Never pack raw bytes 16 bits at a time: lone surrogates may not round-trip.
- **Budget:** GEEB's per-cart cap is settled in milestone 7. Origins can be shared between games (itch.io-style hosts), so every cart on an origin shares the quota.
- **Atomic saves,** as on native: a temp key and then a swap, or two slots with a generation counter. A failed `setItem` must never destroy the last good save.
- **Errors:** map `QuotaExceededError` to a save error the cart sees, with the size. Treat `localStorage` throwing on access as "storage unavailable". Never drop a failed save silently.
- **OPFS can't back checkpoints:** sync access handles only exist in workers, and main-thread writes are promise-based, so a write started in `visibilitychange` may not finish. Use it only for opt-in large async data.
- **Document for carts:** saves don't carry between an embedded build and a standalone one (storage is partitioned by top-level site), and private windows don't keep saves.
- **Open:** does itch.io give each game its own origin? Does Firefox count bytes or UTF-16 units?
