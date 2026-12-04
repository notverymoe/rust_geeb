# Web

**Checked:** 2026-11-20/21, with measurements to 2026-12-13. Re-check browser support each release.

## WebGPU

- **Firefox:** default on Windows (141+) and macOS. On Linux, Nightly only; Beta and stable need `dom.webgpu.enabled`, and blocklisted GPUs also need `gfx.webgpu.ignore-blocklist`. Treat stable on Linux as having no WebGPU.
- **Chrome:** default on Windows, macOS, ChromeOS and Android 12+. On Linux: Intel Gen12+ (144+), and NVIDIA on Wayland with 535.183.01+ (147+).
- **AMD on Linux needs every flag:** `--enable-unsafe-webgpu --ozone-platform=x11 --use-angle=vulkan --enable-features=Vulkan,VulkanFromANGLE`. With `--enable-unsafe-webgpu` alone, Chrome silently hands out SwiftShader: correct but slow and uneven, and `device_type: Cpu` is the tell.
- **No HDR on web:** Firefox has no `rgba16float` canvas and no `colorSpace`, and wgpu's WebGPU backend offers no scRGB.
- **Canvas:** `getPreferredCanvasFormat()` (`bgra8unorm` on desktop, `rgba8unorm` on Android), with `alphaMode: "opaque"`. No sRGB formats, so the present encodes.
- **Optional features** (timestamps, `float32-filterable`, `shader-f16`) vary by browser, OS and GPU. Firefox has no subgroups. Stay on core WebGPU, not compatibility mode.
- **Quirks:**
  - Firefox can report a wrong canvas size for one event (on a zoom reset), corrected in the next.
  - Chrome shifts page colours by one code (`#808080` reads 127), so compare screenshots with a DOM colour on the same machine.

## Logging

- **The levels** come from query parameters: `?rust_log=` for every target, `?geeb_log=` for GEEB's own and `?cart_log=` for the cart's, as in `?geeb_log=trace&cart_log=debug`.
- **Chrome hides `TRACE` and `DEBUG`** until the console's level filter includes Verbose.
- **Chrome prints warnings with their full async stack,** chained through every `requestAnimationFrame` hop, so one warning can run to thousands of lines.

## Timing and activation

- **`performance.now()`** is quantised to 1 ms in Firefox and 100 µs in Chrome. It's finer when cross-origin isolated (20 µs measured in Firefox).
- **`document.timeline.currentTime`:**
  - Inside a `requestAnimationFrame` callback, it equals the callback's timestamp: vsync-aligned, fixed for the frame, no catch-up bursts.
  - Firefox rounds it to 1 ms even when isolated, staying within 0.5 ms of the refresh it counts. Chrome's has 0.1 ms steps.
  - It lags `performance.now()` by about 12 ms in Firefox and 0.3 ms in Chrome, at 60 Hz.
  - With adaptive sync at 180 Hz, both browsers keep it on a fixed 180 Hz grid.
  - `performance.now()` at `RedrawRequested` shows catch-up bursts after slow frames and after the browser's own stalls (26–42 ms); the timeline shows neither.
- **Hidden tabs** throttle timers to about 1 Hz, and Firefox sometimes keeps 50 ms ticks for a while first. Firefox didn't stop `requestAnimationFrame` either: a hidden tab still ran about one frame a second (measured 2026-12-03).
- **User activation** lasts 5 s. Key presses, clicks and touches count everywhere. Pad presses: reportedly a press past 75% counts in Chrome but not Firefox. In Chrome on Linux a pad button press takes pointer lock reliably, except during the cooldown after Esc (below; 2026-12-10). Firefox can't be checked until its lock works. Don't design around a pad press granting activation. The start gate stays. GEEB counts a refused lock as the grab while a pad is connected ([input.md](../design/input.md), "Focus and the grab").
- **Fullscreen and activation:** if the activation has expired by the time GEEB applies a cart's fullscreen request, GEEB has to request it inside the browser's input handler itself. Carts don't see the difference.
- **Workers:** keep decoding on the main thread. SharedArrayBuffer and wasm threads need COOP and COEP.

## Input

- **Keys on the canvas:** winit cancels the browser's default, so F5, F11, F12 and Ctrl+Shift+I do nothing in both browsers (Firefox for Ctrl+Shift+I; measured 2026-12-05/06). Back, forward and middle click don't navigate, autoscroll or paste.
- **Shift+right-click forces Firefox's context menu** past the page. The menu takes focus, and the page never sees Shift's or the button's release.
- **Pads** appear only after a press, which is lost, and keep reporting while the page is unfocused; facts in [gilrs.md](../apis/gilrs.md).
- **Re-locking after Esc:** Chrome refuses a pointer lock request made shortly after the user leaves the lock with Esc, with `SecurityError` (2026-12-10); a later press works. GEEB doesn't retry, since the player's next press is the retry. Firefox is untested, since its lock fails outright for now ([winit.md](../apis/winit.md)).
- **Alt-tab leaves Alt down:** the page sees Alt's press, then the focus loss, and never the release.
- **Wheel notches** arrive as pixel scrolling, about 120 pixels a notch at a device pixel ratio of 1 in Chrome (Firefox looked the same), and sometimes two notches in one event.
- **Zero-length mouse moves** arrive in both browsers.
- **Pointer lock motion is accelerated in Chrome on Linux:** a fast sweep turned about 1.5× further than a slow one over the same distance (2026-12-10), since winit never asks for `unadjustedMovement` there ([winit.md](../apis/winit.md)). The factor depends on the OS pointer profile. Native motion is raw, so tune turning natively.
- **A refused pointer lock is silent in Chrome,** since winit's plain request path drops the promise. GEEB watches `pointerlockerror` and logs each refusal as a warning.
- **A click on the page outside the canvas** doesn't take the grab in Chrome; only the canvas does.

## Saves

- **`localStorage`:** about 5 MiB per origin, shared by every game on that origin (itch.io-style hosts). Going over throws `QuotaExceededError`; check `name`, not the class.
- **Encode as base64.** Never pack bytes 16 bits at a time, because lone surrogates may not round-trip.
- **Atomic:** a temp key then a swap, or two slots with a generation. A failed `setItem` must never destroy the last good save.
- **Errors:** report the quota error to the cart, with the size. A `localStorage` that throws on access means storage is unavailable. Never drop a failure silently.
- **OPFS can't back checkpoints:** main-thread writes are promises that may not finish in `visibilitychange`.
- **Document for carts:** embedded and standalone builds don't share saves, and private windows keep none.
- **Open:** does itch.io give each game its own origin? Does Firefox count bytes or UTF-16 units?
