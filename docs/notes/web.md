# Web

**Checked:** 2026-11-20/21, with measurements to 2026-12-28. Re-check browser support each release.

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
- **Workers:** GEEB starts none, so its Rust decoders run on the main thread. The browser's own image decoder doesn't ("Image decoding" below), and one for heavy tasks is planned ("Tasks in a worker, later"). SharedArrayBuffer and wasm threads need COOP and COEP.
- **Firefox has lone gaps between frames of about 40 ms,** every few seconds, in a page that does next to nothing. Chrome at 180 Hz has some of 33 to 43 with nothing loading (2026-12-28). They aren't GEEB's.
- **Headless isn't a display.** Under `with-display`, Chromium lets frames pile up behind a slow GPU without end (254 after 6 s), where on a real one they slow to its pace, with 2 waiting. So judge pacing and lag under a GPU-bound load on a display. Decode times do carry over.

## Jobs and idle time

Measured 2026-12-28 with the thrasher and with pages of their own, headless and on the maintainer's 60 and 180 Hz monitors.

- **Firefox can give no idle time at all.** It guesses when the next frame is due from the refresh rate it measured, takes off 1 ms, and gives no idle period unless 3 ms is left (`MainThreadIdlePeriod.cpp`, `nsRefreshDriver.cpp`). So at 180 Hz there's none once 1.6 ms of the frame is used.
- **Its guess can be wrong:** in a 60 Hz window beside a 180 Hz monitor, idle periods start with 3.3 to 3.7 ms left, as if at 180 Hz, where 15.6 is right. Why isn't known. Jobs there got their 2 ms minimum and nothing else, and 3.2 s of work took 26 s. Setting `idle_period.min` to 100 in `about:config` reproduces it anywhere.
- **So jobs also work to three quarters of the frame** ([files.md](../design/files.md), "The executor"):

  | 3.2 s of work, yielding every 0.5 ms | Idle time and the minimum | With the share as well |
  |---|---|---|
  | Firefox with no idle time, 60 and 180 Hz | 26.8 and 9.1 s | 4.4 and 4.3 |
  | Firefox otherwise | 3.9 and 5.0 | 3.6 and 4.1 |
  | Chromium | 3.5 and 4.0 | 3.5 and 4.0 |

- **It makes no more frames late** than the minimum alone: 1 in 240 at 60 Hz and 2 in 707 at 180, on the maintainer's Firefox. The exception is work whose steps can't be split: a 2048² JPEG XL went from 18 late frames to 26 over five loads.
- **A share that grew while frames were on time was no good.** Judged by the usual interval, it took frames it had slowed down itself as normal, and dragged a cart's from 5.6 ms to 14.9 in Chrome. Going by the fastest frames can't do that.
- **Jobs beside a busy GPU don't make its frames later:** 24.7 ms a frame alone and 24.4 with jobs in Firefox, and 24.6 either way in Chrome.
- **Hidden tabs load at nearly full speed** in both browsers, minimised or behind another tab: 4.0 s for the same work, while ticks come every one or two seconds.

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

## Data

- **`/data/` goes through the HTTP cache,** like any `fetch`. With `Last-Modified` and no `Cache-Control`, as Python's `http.server` sends, browsers may cache heuristically and skip the server: Chrome kept reading `/data/` files after they'd been moved away (2026-12-14), while Firefox reported `NotFound`. `serve.sh` sends `no-cache`, which revalidates every time. GEEB leaves caching to the host, so a shipped game's server sets its own `Cache-Control`. **Open:** a build-dependent cache buster, so a new build's data isn't served from an old build's cache.
- **Range requests** (`Files::read_range`) work in both browsers, a fresh cache or a warm one (headless Firefox 162 and Chromium 159, 2026-12-30). Python's `http.server` takes none, so `serve.sh` adds them, and `RANGES=0` turns them off again. Then every read is of the whole file, though the browser's cache answers the later ones.

## Image decoding

Checked 2026-12-20.

- **`createImageBitmap(Blob)` decodes on Firefox's main thread** ([bug 1778394](https://bugzilla.mozilla.org/show_bug.cgi?id=1778394), unassigned, patches from 2022 abandoned): a 2k PNG stalls the page for 56 ms. Chrome decodes it off-thread.
- **WebCodecs' `ImageDecoder`** decodes off the main thread in both browsers, JPEG XL included in Firefox. Constructing one copies its input on the main thread (about 12 ms for 33 MB in Chrome) unless the buffer is passed in `transfer`. `isTypeSupported(mime)` checks a format up front.
- **The types `ImageDecoder` takes:** PNG, APNG, JPEG, WebP, JPEG XL, AVIF, GIF and BMP in both Chromium 159 and Firefox 162, with default settings. Only Firefox takes ICO, and neither takes SVG, TIFF, HEIC, EXR or KTX2 (`isTypeSupported`, headless on Linux, 2026-12-24).
- **Exif orientation differs between browsers:** Firefox turns the pixels before handing them over. Chromium's `copyTo` gives them as stored, and reports the turn in the frame's `rotation` and `flip`, which Firefox doesn't have. So whatever `rotation` and `flip` say, or nothing where they're missing, is what's left to do, whatever the file's own metadata says. Checked with all eight cases in JPEG and PNG. Both apply JPEG XL's (same versions). Chromium follows the spec, which puts the metadata in `rotation` (clockwise, applied first) and `flip` (horizontal), and applies them only when a frame is drawn. Firefox hasn't implemented the two ([bug 1995151](https://bugzilla.mozilla.org/show_bug.cgi?id=1995151), new), and no bug covers `ImageDecoder` itself. A proposed `ignoreOrientationMetadata` option is still open ([webcodecs#870](https://github.com/w3c/webcodecs/issues/870)). **A WebP's turn is neither applied nor reported by either** (2026-12-25), so a loader has to turn those itself.
- **`copyTo`'s alpha is unspecified:** `ImageDecoderInit` lost `premultiplyAlpha` in 2022 ([webcodecs#508](https://github.com/w3c/webcodecs/issues/508)), and the spec doesn't say whether RGBA output is premultiplied. [webcodecs#972](https://github.com/w3c/webcodecs/issues/972) (open, from a Firefox engineer, 2026-10) proposes straight colour at every API boundary, with a Chromium editor agreeing and draft spec commits. No bug covers an `ImageDecoder` frame's readback; the WPT alpha tests use only opaque colours and transparent black, which can't tell the two apart. Today `copyTo` gives colour premultiplied with rounding in Firefox and straight in Chrome. Chrome's straight colour has been through premultiplication, so it loses precision at low alpha, but premultiplying it again with rounding recovers Firefox's bytes exactly. Both zero colour under alpha 0. Opaque pixels come back exact, with `colorSpaceConversion: "none"` ignoring `gAMA` and `sRGB` chunks.
- **Its frames are `VideoFrame`s,** often YUV (I420) for lossy JPEG and WebP. `copyExternalImageToTexture` converts. `copyTo` blocks the main thread for its whole run in both browsers, though it returns a promise. Asked for `format: "RGBA"`, that's 22–33 ms for a 4k image. A `rect` of rows per call slices it in Chromium, but Firefox 162 converts the whole frame again for every call, so bands cost far more than one call. In the frame's own format, 4k is 2–7 ms in all, in any bands. So read `BGRX` as it is, which is every frame in Firefox, and ask for RGBA only for `I420`, in bands of an even number of rows: Chromium gives wrong colours for odd ones, without an error (2026-12-25). Close each frame promptly, since it holds decoder memory until garbage collection.
- **JPEG XL means the browser's decoder:** jxl-rs in wasm decodes at 4–5 MP/s lossless, and lossy can't be sliced under a frame at 2k or more (the longest `process` call is 13–14 ms however little input it's fed).
- **What still blocks the page,** in Rust: a WebP, whole; a progressive JPEG's largest scan, up to 24 ms at 2048²; an OpenEXR's DWAB block, 47; and JPEG XL's floor above. Everything else yields within about 4 ms, but for ETC1S ("Loading textures" below).
- **The decode bench** measured the browsers' own calls: a local tool kept outside the repository, `geeb-decode-bench`, with its own README. A static page times the wasm decoders in a worker and, on the page's own thread, the browser decoders against a ping loop that records the longest stall; `examples/native_bench.rs` gives the native baseline.
- **web-sys gates `ImageDecoder`** behind `--cfg=web_sys_unstable_apis`. `VideoFrame`, `copyTo` included, is stable, and wgpu accepts a `VideoFrame` as a copy source, but Firefox's WebGPU doesn't yet ([bug 1922100](https://bugzilla.mozilla.org/show_bug.cgi?id=1922100), assigned, no fix landed), so `copyExternalImageToTexture` from a frame works in Chrome only. Hand-written `#[wasm_bindgen]` externs avoid the cfg and compile under `#![forbid(unsafe_code)]`.
- **The largest image `ImageDecoder` takes:** Chromium takes 16384 pixels a side and fails at 32768. Firefox takes at least 65535 (Chromium 159 and Firefox 162, 2026-12-25).
- **Firefox decodes files that are cut short,** down to a tenth of their length, and reports them as `complete`. Chromium rejects them (same versions). A loader has to check that a file is whole before handing it over.
- **Damage it doesn't notice:** Firefox decodes a PNG whose checksum is wrong, which Chromium rejects. Neither notices damage inside a JPEG or WebP, and nor do the Rust decoders, since those have no checksums. Both reject a damaged JPEG XL.
- **`colorSpaceConversion: "none"` holds** for ICC profiles, `cICP` and `gAMA`, and for JPEG XL of any encoding, PQ included: the values are the Rust decoders', in both.
- **Lossy colour against the Rust decoders:** Firefox's is exact. Chromium's differs by up to 10 in 255 with subsampled JPEG and WebP, and by 1 at most without.
- **`privacy.resistFingerprinting` removes `ImageDecoder`** from Firefox. Its lighter `fingerprintingProtection` leaves both it and the pixels alone.
- **A promise costs a job about a frame,** since the job is only woken once the drain it was in is over. Work that waits on several should start them together.

### Loading textures

The `textures` cart on the maintainer's machine (2026-12-28, 5950X and RTX 2070 SUPER), in Chrome 158 and Firefox 164 at 180 Hz, where a frame is 5.6 ms. Images are 2048², and each figure is Chrome's and then Firefox's.

| | Arrives after | Longest step | Upload | Late frames a load |
|---|---|---|---|---|
| UASTC, 12 mips | 101 and 116 ms | 4 and 4 ms | 1.0 and 3.6 ms | none |
| ETC1S, 12 mips | 17 and 20 | 13 and 15 | 0.8 and 2.1 | 1 |
| ETC1S with alpha | 24 and 28 | 19 and 21 | 0.8 and 3.6 | 1 |
| PNG, in Rust | 57 and 104 | 2 and 2 | 1.8 and 9.5 | 0 and 2 |
| PNG, by the browser | 58 and 83 | 3 and 8 | 1.8 and 9.6 | 1 and 2 |
| JPEG, by the browser | 36 and 74 | 3 and 3 | 2.0 and 9.5 | 0 and 2 |
| JPEG XL, by the browser | 51 and 91 | 3 and 4 | 2.0 and 9.5 | 1 and 2 |
| JPEG XL, in Rust | 196 and 255 | 12 and 14 | 1.7 and 9.4 | 1 and 5 |
| WebP, by the browser | 108 and 148 | 3 and 3 | 1.8 and 9.6 | 0 and 2 |
| WebP with alpha, in Rust | 195 and 214 | 195 and 215 | 2.0 and 10.0 | the whole decode |
| OpenEXR, as 16-bit floats | 97 and 126 | 4 and 3 | 2.2 and 23.7 | 2 |

- **In Firefox it's uploads that make frames late.** They block for 0.6 to 0.75 ms a MiB, whatever the format, so large ones are the cart's to spread over frames.
- **2 MiB a frame keeps them short:** `TextureUpload` with that budget, one call a tick, took 0.4 ms at the median in Chromium and 1.3 in Firefox, and 2.5 at the worst of 845 calls in each (headless, 2026-12-28). Several calls in one frame can still block Chromium for 10 to 20 ms, so the budget is for the frame, not the call.
- **Many at once go through `TextureUploadQueue`,** measured with the `texture_stream` cart (headless at 60 Hz, 2026-12-29): 96 textures, 227 MiB, at 120 MiB a second. Every texture has a usable level after 167 ms in Chromium and 175 in Firefox, against 1.9 s one after another, and the whole lot takes 2.0 s. The calls take 0.5 ms at the median in Chromium and 1.5 in Firefox.
- **Firefox can lose the device over too much in one frame,** with "Out of memory", though the GPU has plenty (Firefox 162, 2026-12-29): 64 MiB of `writeTexture` was fine and 128 wasn't. Chromium took 512.
  - **The cause is a check in `wgpu`,** `InstanceDescriptor::memory_budget_thresholds`, which Firefox turns on: it refuses an allocation that would take a heap past 95% of its budget, and gives up the device past 99%. Staging memory is checked against the part of video memory the CPU can write to, and without Resizable BAR that's 246 MiB on the development machine's NVIDIA card, shared with every other program. Its log names that heap.
  - **It would have fitted.** Without the check, the same writes work natively up to 512 MiB, since the allocator falls back to system memory. GEEB leaves the check off natively.
  - **So the limit depends on the machine** and on what else is running, and a GPU with Resizable BAR should have far more room (not tested). `geeb-util-wgpu` never uploads more than 8 MiB in a call on web. At that every frame, 227 MiB went through in Firefox with nothing refused and no late frames. A cart's own `write_texture` calls still can.
  - **It's known upstream** ([#9745](https://github.com/gfx-rs/wgpu/issues/9745)), with a fix in review ([#11065](https://github.com/gfx-rs/wgpu/pull/11065)). Staging in that memory at all is a regression since wgpu 28 ([#10484](https://github.com/gfx-rs/wgpu/issues/10484)), also with a fix open ([#11416](https://github.com/gfx-rs/wgpu/pull/11416)). It affects native uploads too, so time `TextureUploadQueue`'s default rate again once a release has it. Checked 2026-12-29.
- **The browser's decoder is worth it most for JPEG XL and WebP.** For PNG it's a draw in Chrome.
- **Compiling shows once:** JPEG XL's first load has a step of about 29 ms, and 6 after that at 1024².

## Saves

- **`localStorage`:** about 5 MiB per origin, shared by every game on that origin (itch.io-style hosts). Going over throws `QuotaExceededError`; check `name`, not the class.
- **Encode as base64.** Never pack bytes 16 bits at a time, because lone surrogates may not round-trip.
- **One `setItem` is atomic:** the HTML standard throws `QuotaExceededError` before the value is stored, so a refused write leaves the old value (checked 2026-12-13). Anything spread over several keys would need a temporary key and a swap; NVRAM is one value.
- **Errors:** report the quota error to the cart. A `localStorage` that throws on access means storage is unavailable. Never drop a failure silently.
- **OPFS can't back checkpoints:** main-thread writes are promises that may not finish in `visibilitychange`. It backs `/save/` instead, whose writes are asynchronous; checkpoints write NVRAM, in `localStorage`.
- **OPFS writes from the main thread** go through writable streams (`createWritable`), in Chrome and in Firefox since 111. In every browser, a stream writes into a copy that replaces the file only on `close()`, so an interrupted write leaves the earlier file. Its synchronous access handles are worker-only.
- **OPFS errors** (the File System Standard): a missing entry rejects with `NotFoundError`, and one of the wrong kind (a directory where a file was asked for, or the reverse) with `TypeMismatchError`; an invalid name is a `TypeError`. A write over the quota rejects with `QuotaExceededError` and leaves the file unchanged; `createWritable` itself doesn't check quota. `localStorage` also throws `QuotaExceededError`, now its own subclass of `DOMException`, with the same name.
- **OPFS orders nothing** (the File System Standard, checked 2026-12-13): `createWritable` takes a shared lock, so several streams can hold one file and the last `close()` wins; `getFile` takes no lock and copies the file as it stands, so a read during a write gets the old contents, or an empty file on a first save, since `getFileHandle` with `create` makes it empty at once. Browser tasks from `spawn_local` interleave at every `await` (one first-in-first-out queue run from microtasks), so GEEB runs `/save/` operations one at a time, in the order asked.
- **OPFS names are case-sensitive** in Firefox and Chrome. WebKit follows the host's filesystem, so it's case-insensitive on macOS and iOS, which aren't targets. GEEB doesn't check case on web, for `/save/` or for `/data/`, whose case is the server's.
- **Document for carts:** embedded and standalone builds don't share saves, and private windows keep none.
- **Embedded games are third-party frames,** and browsers restrict a third-party frame's storage, all of it, OPFS included: Chrome and Firefox partition it by the top-level site, so it persists but apart from the same game opened directly; Brave makes it ephemeral and clears it soon after the player leaves. An itch.io thread (2025-10) traced "randomly lost" saves to Brave's ephemeral storage. `navigator.storage.persist()` only guards against eviction, not this. A save the player exports and imports as a file is the dependable fallback ([save-transfer.md](../features/save-transfer.md)).
- **itch.io** runs HTML games in an iframe from `html-classic.itch.zone` (2025), apparently one origin for every game, so they share its storage quota.
- **Open:** does Firefox count bytes or UTF-16 units? Does Brave's ephemeral storage cover OPFS (expected, since it covers a third-party frame's storage generally)? Can the Storage Access API unpartition non-cookie storage in Chrome, Firefox and Brave?

## Memory64, not worth it

Checked 2026-12-25. Its only gain is more than 4 GiB of memory, up to 16 in browsers.

- **The browsers have it:** a 16 GiB memory grows in both Chromium 159 and Firefox 162, tried headless.
- **It's slower,** since engines can't drop bounds checks as they do for 32-bit addresses. Mozilla measured 32-bit about 17% faster on one machine, and [SpiderMonkey's advice](https://spidermonkey.dev/blog/2025/01/15/is-memory64-actually-worth-using.html) is to use it only for more than 4 GiB.
- **Rust isn't ready:** `wasm64-unknown-unknown` is tier 3, untested by the project, and has no prebuilt std, so it needs nightly. wasm-bindgen 0.2.130 has code for it, but SIMD intrinsics there are still unstable.
- **Instead, for memory:** upload a large set of textures in parts, dropping each before the next, since wasm memory never shrinks.

## Tasks in a worker, later

Heavy work, starting with texture loads, run in a worker with a wasm instance of its own. It needs neither shared memory nor cross-origin isolation, unlike the threads below. Worked through and measured on 2026-12-25; nothing is built.

What it adds to taking turns and the read budget ([textures.md](../design/textures.md)):

- **No stalls** from what the browser can't decode and GEEB can't split, such as a WebP with alpha, or an ETC1S level. UASTC, the main Basis target, can be split ([basisu.md](../apis/basisu.md)).
- **A heap of its own,** of up to 4 GiB, which goes back to the system when the worker ends. Running out of memory there doesn't have to end the game.

The design so far:

- **It belongs to `geeb-core-jobs`,** and takes any task. A task is a type of plain data with an async function. The call sends it off and returns a future, and dropping that cancels it at its next yield.
- **Natively it's an ordinary job,** and the task and its buffers are moved. Debug builds could still pass it through RON, so that a task which doesn't survive that fails there too.
- **A task gets less than a `JobCtx`:** no `/save/`, whose reads queue behind the page's writes. Its files come in as buffers or as addresses to fetch.
- **Messages** are a RON body, with buffers transferred beside it. The worker needs to be told to start a task and to cancel one. The page needs to hear that it's ready, that a task finished, and that one panicked. A task's own errors are part of its result.
- **One wasm:** the worker starts from `geeb_main!`, with the page's compiled module.
- **No registering,** by function-table index (below), so a crate such as `geeb-textures` can have tasks that the cart never hears of.
- **`geeb-textures`' `load` runs there whole,** `ImageDecoder` included, and on the page where there's no worker. Its pixels come back in a transferred buffer.
- **One worker by default,** since each has its own memory peak.
- **Open:** how `Jobs` runs without a `window`; whether a panic can be told from running out of memory, since a panic should end the game as a job's does; and how many tasks run at once, as a setting or as a category given on spawn.

Measured headless in Chromium 159 and Firefox 162, with `geeb-textures`' Rust decoders in the worker:

- **Buffers are transferred:** 16 MiB there and back takes 0.06 ms in both browsers, against 12 to 18 ms cloned, which also blocks the sender for 3 to 5. Wasm's own memory can't be transferred, so each side copies between its heap and a buffer of JS's, at 1 to 2 ms for 16 MiB.
- **Shared buffers gain nothing over that,** and need cross-origin isolation.
- **A small message** takes 0.02 ms there and back with the page idle, as RON text or a JS object. Writing and reading a request as RON takes about 15 µs.
- **A whole load** of a 2048² image with alpha adds 3 to 10 ms to its decode, more with the page busy for 10 ms of each frame, and no frame was late. Letting the worker fetch the file instead costs up to 13 ms more, from a local server.
- **Starting a worker** takes 6 ms in Chromium and 11 in Firefox given the page's compiled module, and 14 and 29 if it fetches its own.
- **Several workers scale:** 16 WebPs take 2.6 s on one, 1.3 on two and 0.7 on four in Chromium.
- **A panic in the worker** reaches its JS as an error, and the page carries on.
- **Workers have** `ImageDecoder` with the same pixels, `fetch` and the origin's private files. They have no `window`.
- **A task needs no registering:** the worker gets the page's own compiled module, so a function has the same index in both function tables. The page sends the index of a function made for the task's type, and the worker calls it through its table. It held for four types, two of them generic, in dev, release and `wasm-opt` builds, under `#![forbid(unsafe_code)]`. An index means nothing to another build.
- **wgpu 31 has `Queue::as_webgpu`,** so a buffer from the worker could be uploaded without entering the page's heap. Not tried.

## Threads, later

Web builds are single-threaded. A threaded build could come later as an opt-in second web build behind a feature, never the only one. Worked through on 2026-12-15, not tried; re-check the toolchain before starting.

- **The cart API is ready:** jobs are `'static + Send` on every platform, results show from the tick after the spawn, both drivers sit behind one API, and jobs do no GPU work. A threaded build runs what is essentially the native driver on web workers, with no change to carts.
- **Toolchain:** std ships for `wasm32-unknown-unknown` without atomics, so threads need `+atomics,+bulk-memory` and std rebuilt on nightly (`-Zbuild-std`), as a build configuration of its own. Believed still nightly-only; unchecked.
- **Hosting:** shared memory needs cross-origin isolation, through the COOP and COEP headers. `serve.sh` can send them; many hosts can't, which is why the single-threaded build stays.
- **Workers:** `std::thread::spawn` doesn't work there. Each worker instantiates the same module over the shared memory through a JS shim, as `wasm-bindgen-rayon` does. Shared memory declares its maximum up front, and large reservations can fail on mobile browsers.
- **The main thread can't block:** browsers forbid blocking waits there, and `memory.atomic.wait` is expected to trap as `Atomics.wait` throws, so any contended `std::sync::Mutex` on the main thread traps.
  - async-task's state machine uses only atomics, so polling cart handles is safe.
  - async-executor's `spawn` takes a `Mutex` that workers also take as tasks finish, so a spawn from the main thread could rarely trap.
  - Every lock the main thread touches needs auditing, and patching or wrapping where it can contend. That's why `wasm-bindgen-rayon` asks for everything to run off the main thread, which GEEB can't do while winit's events arrive there.
- **Rayon** would run through `wasm-bindgen-rayon`, giving batch jobs real parallelism on web, with the same rule: a job's worker may block on it, the main thread never.
- **Until then, keep the door open:** where there's a choice, the main thread takes no lock that workers also take. It costs nothing now and saves the audit later.
