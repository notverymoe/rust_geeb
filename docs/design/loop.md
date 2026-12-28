# Main loop and the cart

**Status:** built (milestones 1, 2 and B0, B1's tooling, and B3's `Tick`), except items marked *(not built)*. The code has the exact signatures.

## The cart

- **The `Cart` trait** has four methods: `prepare` describes the cart (its config and an init closure); `tick` advances the game by a `dt`; `draw` renders the current state; and `event` handles a `CartEvent`, doing nothing by default. All but `prepare` take `&mut self` and a `&mut CartCtx`.
- **Entry:** `geeb_main!(MyCart, qualifier, organization, application)` writes `main` from `MyCart::prepare()`, with the cart's identity, which names where its saves live ([files.md](files.md), "Where the files live"). `main` returns `()` on every platform.
- **Init:** a boxed `FnOnce(&mut CartCtx<'_>) -> Result<MyCart, Box<dyn Error>>`, run once the GPU is ready.
- **State:** the runtime is generic over the cart and holds a `CartState` (not ready, holding init; running; failed), swapped with `mem::replace`.

## Ticks and draws

- **`tick`** is game logic and always runs. **`draw`** renders the state `tick` left, can run without a `tick` before it, and never advances the game.
- **No engine fixed step,** and determinism isn't a goal. Carts run their own accumulators, reading input once per tick, outside the step loop. The fixed `dt` under "Scripted runs" is a testing aid, not a step.
- **A redraw acquires first,** then runs `tick` and `draw`. A failed acquire runs nothing: a `Timeout` requests another redraw, and otherwise the fallback tick covers.
- **The fallback tick** (`ControlFlow::WaitUntil`) is due `max_dt` after the last run of any kind. It covers no surface, minimised windows (Wayland stops frame callbacks) and hidden tabs (about 1 Hz). It sets `undrawn_tick`, so the next redraw that acquires only draws.
- **Ticks are at least `min_dt` apart** (default 1 ms, zero allowed). A redraw sooner only draws, and the next tick's `dt` covers the gap.
- **`Tick`** is a tick's number, from `CartCtx::tick`: `Copy`, ordered, and made only by GEEB, so a cart can keep it as a compact key. It advances before every tick, fallback ticks included, and not on redraws that only draw. A job's handle takes it to tell whether its result may show ([files.md](files.md), "Load jobs"), so a stale one can only delay a result.
- **There's no second tick after `draw`** to pick up what jobs finished meanwhile, since results never show in the tick they were spawned in.
- **A frame starts for the jobs** before the cart runs in it, since on web they get what the cart leaves.
- **Uploads can happen in any callback.** GEEB submits after each callback; events delivered together may share one submit. Submits go ahead even when empty, because that's what flushes `write_buffer` staging. `draw`'s submit carries the present.
- **Control requests** (exit, framebuffer sizing and the like) are applied after the callback returns.
- **Redraws continue while the window is covered.** winit doesn't report occlusion on Wayland, Windows or Android, and KWin keeps sending frame callbacks to covered windows. It costs power, not correctness.

## `dt`

- **Raw:** the time since the last tick, clamped to `[min_dt, max_dt]`. No smoothing or snapping: those cost a hidden policy, a settling delay and a VRR escape path, and a lock on the wrong period speeds the game up. The jitter left is about one clock quantum.
- **`max_dt` defaults to 53 ms,** which avoids every whole number of refreshes from 60 to 240 Hz, so a three-refresh hitch doesn't race the fallback deadline. Below about 19 fps the game runs slow, which is accepted.
- **Types:** time is a `Duration` throughout. `geeb::time` re-exports `Instant` and `Duration` (`std::time` on native, `web_time` on web).
- **Tick timestamps:**
  - Native redraws use the acquire's own `Instant::now()` reading, the one `FrameTiming` records, so diagnostics and `dt` share a stamp.
  - Web redraws read `document.timeline.currentTime`, which is vsync-aligned and has no catch-up bursts. Fallback ticks read `performance.now()` minus the timeline's lag behind it (about 12 ms in Firefox, 0.3 ms in Chrome).
  - Times never go backwards.
  - Fingerprinting resistance (`privacy.resistFingerprinting`) and its coarser clock aren't designed for: players who play games online don't use it.
- **Frame latency:** `PresentSettings::maximum_frame_latency`, default 2, clamped to 1 or 2 (a hint the backend can narrow further; per-backend ranges in [wgpu.md](../apis/wgpu.md)). It made no difference on Wayland, where frame callbacks pace the loop; Windows is where 1 and 2 should differ. It has no effect on web.
- **Frame statistics:** `CartCtx::perf_mon(&self) -> &PerfMon`, in every build, reporting only.
  - `PerfMon::average_frame_time(&self) -> Option<Duration>`: the average over a sliding window of `TimingSettings::period_frame_time_avg` (default 1 s), from the same stamps as `dt`. Each redraw that acquires is recorded before the cart runs, draw-only ones included; fallback ticks aren't.
  - The interval crossing the window's start counts whole, so a hitch longer than the period still shows.
  - A fallback tick a full period after the last present returned, and at least two `max_dt`s, means nothing was drawing, so it empties the window, as does one before any present; a sooner one follows a hitch or a slow frame and keeps it. Both sides of that check are `Timestamp`s, so on web it isn't thrown by the timeline's lag.
  - The average is `None` until a full period has passed, at startup and after an idle stretch.
  - The lows come later, as more methods, over a longer window: a 1% low over one second at 60 Hz is under one frame.
  - Checked exact against the timing cart's replay on native and in Firefox (2026-12-03).
- **Per-frame timing,** behind `diagnostics`: `CartCtx::frame_timing(&self) -> &FrameTiming`, for timing carts. A per-redraw log line from the runtime was rejected: it floods the browser console and makes its format a contract.

## Startup

1. **`can_create_surfaces`:** create the window and surface, then request the adapter and device as one future, behind `request_gpu`. B5 moves native onto the wgpu-hal path, which is synchronous inside the same future.
2. **The result arrives through the proxy,** on native too: `pollster` drives the future there, `spawn_local` on web.
3. **GPU ready:** create the framebuffer, configure the surface if one exists, and run init.

- If the surface was destroyed while the request was pending, init still runs.
- Before init, the runtime tracks resize and focus itself, a close request exits directly, and input is ignored. Focus changes and pad connections still reach the input manager, so the controller starts with the right focus and knows every pad.
- The runtime implements winit's `ApplicationHandler` directly, with no forwarding wrapper.

## Errors and logging

- **Fatal errors go to the cart's `CartReport`,** as `&dyn Display`. The first fatal error wins.
- **What's fatal:** every uncaptured wgpu error, and a lost device (the device-lost callback is registered). Software adapters are accepted.
- **On web,** the first uncaptured error always arrives (Firefox deduplicates later ones), and `device.lost` is the reliable signal after it.
- **The default handler** prints to the console. *(Not built; B4:)* on web it also shows the error in the page, and a cart with its own report owns the page.
- **The web panic hook** writes to the console. *(Not built; B4:)* it also writes the message into the page. With `panic = "abort"`, a panic otherwise freezes the canvas, and wgpu panics there on WebGPU error types it doesn't know. The hook still runs before the abort.
- **Logger:** GEEB installs its own, backing off if one is already installed. Three levels, each a level name: `RUST_LOG` sets every target's base (info without it), and `GEEB_LOG` and `CART_LOG` set GEEB's own targets and the cart's, falling back to the base. On web they're the query parameters `rust_log`, `geeb_log` and `cart_log`. The cart's crate is named by `geeb_main!`, from the module it's invoked in.

## Scripted runs

Behind `diagnostics`, so a run can drive a cart with nobody at the machine. Each setting is read once at startup.

- **A fixed `dt`:** `GEEB_FIXED_HZ` (or `?geeb_fixed_hz=` on web) replaces every tick's `dt`, the cart's and the input integration's, with one period of that rate. Which runs tick doesn't change, so on a display faster than the rate the game runs fast. Frame statistics and per-frame timing stay real.
- **An input script,** natively only: `GEEB_INPUT_SCRIPT` names a RON file with `events`, a list of pairs of a game time in seconds and a raw input event written as its variants are named, and an optional `exit_at` in seconds. Game time is the sum of the ticks' `dt`, and each event is fed just before the first tick that starts at or after its time. With a fixed `dt`, a cart that only depends on its input and `dt` logs the same on every run.
- **The script owns input** for the whole run, after its last event too: the real devices, focus and grab are ignored, and the real pointer is never grabbed. A script that wants input to reach the cart starts with `Focus(true)` and `Mouse(Grab(true))`. A script that can't be read or parsed is fatal before the event loop starts.

## Debug aids

Also behind `diagnostics`, for any run.

- **A frame-time log:** `GEEB_FRAME_TIME_LOG` (or `?geeb_frame_time_log=`) logs `PerfMon`'s average frame time every so many seconds, counted from the first redraw. An idle stretch logs once when drawing resumes, rather than catching up.
- **Raw input for debug controls:** `CartCtx::raw_input` returns every raw event the tick covers, before bindings and focus, so debug functions can use any key without taking a button from the player's layout. During a scripted run, these are the script's events.

## The cart context

- One `CartCtx<'a>` serves every callback. Fields are borrowed and getters return `&'a`, so a cart can hold the device and framebuffer while the encoder is borrowed.
- **Now:** the device, the queue, an encoder per callback (submitted by GEEB), the framebuffer, control requests (exit, framebuffer sizing, the right analog's mode, captures), the frame statistics, the cart's files and load jobs ([files.md](files.md)), the current `Tick`, and input: each player's controller and the game's focus ([input.md](input.md)). Behind `diagnostics`: per-frame timing (under `dt` above) and raw input ("Debug aids").
- **Joining later:** saves (B4), audio (B9).
- A method whose meaning depends on the callback says so in a "Meaningful in:" doc line, not in its types.

## Events

`CartEvent` is passed by value and `#[non_exhaustive]`. Built:

- `FramebufferReconfigured`, sent before `tick` and never for the first framebuffer.
- `CaptureFinished`, with the `capture` feature, sent before `tick` a few runs after a capture request, with the saved file's name or the error ("Frame capture" below).

*Not built (B4):*

- `Suspended`, `Resumed`. There's no focus event: carts poll the context's focus and choose to pause, which covers the window's and the pointer grab's ([input.md](input.md)).
- `Checkpoint(Suspending | Exiting)`: the one place to save, on every platform.
- `CloseRequested`, which the cart can cancel.
- `Exiting(WindowClosed | Terminated | Unloading)`. `Terminated` is reserved.

**Order:**

- Backgrounding: `Checkpoint(Suspending)`, then `Suspended` if the surface goes.
- Window close: `CloseRequested`, then, if it isn't cancelled, `Checkpoint(Exiting)` and `Exiting(WindowClosed)`.
- Page unload: `Checkpoint(Exiting)`, then `Exiting(Unloading)`.

**Where checkpoints come from:**

- **Desktop:** only before an exit GEEB sees. Minimising isn't a suspend. With no exit callback in winit, GEEB sends the close sequence itself, then calls `exit()`; the runtime's `Drop` is the backstop.
- **Web:** `Checkpoint(Suspending)` when the page becomes hidden, read from GEEB's own `visibilitychange` listener (winit's `Occluded` also fires when the canvas scrolls away), with `pagehide` as a backstop. A bfcache `pagehide` arrives as `suspended()`. Any other makes winit drop the runtime, whose `Drop` sends the exit pair.
- **Android:** early, on the first of focus loss or `destroy_surfaces`, and again on `suspended`. A save started in `suspended` isn't guaranteed to finish before the process becomes killable, so the early one matters, and saves stay small. Focus loss never sends `Suspended`, since dialogs and multi-window cause it too. Measured facts are in [android.md](../notes/android.md).
- **Not handled:** OS shutdown and signals. Carts that care also save at natural points.

## Frame capture

With `geeb`'s `capture` feature, off by default: it adds a PNG encoder, about 60 KiB gzipped on web, to any build that has it, whether the cart captures or not. A cart that captures turns it on in its manifest, as the shadows cart does, and asks with `CartCtx::request_capture`, giving the target and a name for the file.

- **Two targets:** the framebuffer at its own size, or the surface as presented, scaled and letterboxed at the surface's size. Both are drawn by the present's own shader into an sRGB texture, so they encode exactly as the present does. The surface itself is never read, since surfaces don't guarantee `COPY_SRC` and canvases have no sRGB format.
- **Asynchronous everywhere:** the image is recorded after the run that asked, so it shows what that run drew, then read back through a mapped buffer, checked before each later run, since web can't wait on a map. GEEB never polls the device for it ([rendering.md](rendering.md)). The cart never gets the pixels.
- **Saving:** through the cart's files, outside the VFS. Natively a PNG in the capture directory (`captures/` in the working directory, unless `CartConfig::files` or `GEEB_CAPTURE_DIR` says otherwise), under the name the cart gave, with `-2`, `-3` and so on added if that file exists, picked and written atomically on the files' I/O thread; on web a download, which the browser renames if needed. Only the name's last path component is used, with `:` counting as a separator.
- **Order:** captures finish in the order asked. One still coming back from the GPU holds back the writes of those behind it, and `CaptureFinished` arrives in the first run after its write completes.
- **Checked** through the shadows cart: both targets natively, letterboxed surface included, and the web download in Chrome and Firefox (2026-12-13); natively again once captures went through the files, with a repeated name numbered (2026-12-13).
- **HDR:** the present is SDR only so far, so captures are 8-bit sRGB. Capturing the surface once HDR is built is open.

## Open

- **Cancelling a close:** an owned token, `CloseRequested(CloseRequest)` wrapping `Rc<Cell<bool>>`, keeps `CartEvent` free of lifetimes and `Clone`, for one allocation per request. The alternative is a `close_requested` method returning a `CloseResponse` enum, checked at compile time but a second method for wrappers to forward. A borrowed token is ruled out.
- **`CartCtx`'s encoder borrow:** whether holding it mutably gets in the way. Blackout settles it.
