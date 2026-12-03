# Main loop and the cart

**Status:** built (milestones 1, 2 and B0), except items marked *(not built)*. The code has the exact signatures.

## The cart

- **The `Cart` trait** has four methods: `prepare` describes the cart (its config and an init closure); `tick` advances the game by a `dt`; `draw` renders the current state; and `event` handles a `CartEvent`, doing nothing by default. All but `prepare` take `&mut self` and a `&mut CartCtx`.
- **Entry:** `geeb_main!(MyCart)` writes `main` from `MyCart::prepare()`. `main` returns `()` on every platform.
- **Init:** a boxed `FnOnce(&mut CartCtx<'_>) -> Result<MyCart, Box<dyn Error>>`, run once the GPU is ready.
- **State:** the runtime is generic over the cart and holds a `CartState` (not ready, holding init; running; failed), swapped with `mem::replace`.

## Ticks and draws

- **`tick`** is game logic and always runs. **`draw`** renders the state `tick` left, can run without a `tick` before it, and never advances the game.
- **No engine fixed step,** and determinism isn't a goal. Carts run their own accumulators, reading input once per tick, outside the step loop.
- **A redraw acquires first,** then runs `tick` and `draw`. A failed acquire runs nothing: a `Timeout` requests another redraw, and otherwise the fallback tick covers.
- **The fallback tick** (`ControlFlow::WaitUntil`) is due `max_dt` after the last run of any kind. It covers no surface, minimised windows (Wayland stops frame callbacks) and hidden tabs (about 1 Hz). It sets `undrawn_tick`, so the next redraw that acquires only draws.
- **Ticks are at least `min_dt` apart** (default 1 ms, zero allowed). A redraw sooner only draws, and the next tick's `dt` covers the gap.
- **Uploads can happen in any callback.** GEEB submits after each callback; events delivered together may share one submit. Submits go ahead even when empty, because that's what flushes `write_buffer` staging. `draw`'s submit carries the present.
- **Control requests** (exit, fullscreen and the like) are applied after the callback returns.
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
  - `PerfMon::average_frame_time(&self) -> Option<Duration>`: the average over a sliding window of `CartConfig::period_frame_time_avg` (default 1 s), from the same stamps as `dt`. Each redraw that acquires is recorded before the cart runs, draw-only ones included; fallback ticks aren't.
  - The interval crossing the window's start counts whole, so a hitch longer than the period still shows.
  - A fallback tick at least half of `max_dt` after the last present returned (or before any present) means nothing was drawing, so it empties the window; a sooner one follows a hitch and keeps it. Both sides of that check are `Timestamp`s, so on web it isn't thrown by the timeline's lag.
  - The average is `None` until a full period has passed, at startup and after an idle stretch.
  - The lows come later, as more methods, over a longer window: a 1% low over one second at 60 Hz is under one frame.
  - Checked exact against the timing cart's replay on native and in Firefox (2026-12-03).
- **Per-frame timing,** behind `diagnostics`: `CartCtx::frame_timing(&self) -> &FrameTiming`, for timing carts. A per-redraw log line from the runtime was rejected: it floods the browser console and makes its format a contract.

## Startup

1. **`can_create_surfaces`:** create the window and surface, then request the adapter and device as one future, behind `request_gpu`. B8 moves native onto the wgpu-hal path, which is synchronous inside the same future.
2. **The result arrives through the proxy,** on native too: `pollster` drives the future there, `spawn_local` on web.
3. **GPU ready:** create the framebuffer, configure the surface if one exists, and run init.

- If the surface was destroyed while the request was pending, init still runs.
- Before init, the runtime tracks resize and focus itself, a close request exits directly, and input is ignored.
- The runtime implements winit's `ApplicationHandler` directly, with no forwarding wrapper.

## Errors and logging

- **Fatal errors go to the cart's `CartReport`,** as `&dyn Display`. The first fatal error wins.
- **What's fatal:** every uncaptured wgpu error, and a lost device (the device-lost callback is registered). Software adapters are accepted.
- **On web,** the first uncaptured error always arrives (Firefox deduplicates later ones), and `device.lost` is the reliable signal after it.
- **The default handler** prints to the console. *(Not built; B5:)* on web it also shows the error in the page, and a cart with its own report owns the page.
- **The web panic hook** writes to the console. *(Not built; B5:)* it also writes the message into the page. With `panic = "abort"`, a panic otherwise freezes the canvas, and wgpu 30.0.2 panics on `GPUInternalError` there. The hook still runs before the abort.
- **Logger:** GEEB installs its own, backing off if one is already installed. The level comes from `GEEB_LOG` on native and `?geeb_log=` on web.

## The cart context

- One `CartCtx<'a>` serves every callback. Fields are borrowed and getters return `&'a`, so a cart can hold the device and framebuffer while the encoder is borrowed.
- **Now:** the device, the queue, an encoder per callback (submitted by GEEB), the framebuffer, control requests, and the frame statistics. Per-frame timing is there too, behind `diagnostics` (both under `dt` above).
- **Joining later:** input (B1), load jobs (B4), saves (B5), audio (B6).
- A method whose meaning depends on the callback says so in a "Meaningful in:" doc line, not in its types.

## Events

`CartEvent` is passed by value and `#[non_exhaustive]`. Built: `FramebufferReconfigured`, sent before `tick` and never for the first framebuffer.

*Not built (B5):*

- `FocusChanged(bool)`, `Suspended`, `Resumed`.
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

## Open

- **Cancelling a close:** an owned token, `CloseRequested(CloseRequest)` wrapping `Rc<Cell<bool>>`, keeps `CartEvent` free of lifetimes and `Clone`, for one allocation per request. The alternative is a `close_requested` method returning a `CloseResponse` enum, checked at compile time but a second method for wrappers to forward. A borrowed token is ruled out.
- **`CartCtx`'s encoder borrow:** whether holding it mutably gets in the way. Blackout settles it.
