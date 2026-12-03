# winit

**Pinned:** `=0.31.0-beta.4` (2026-10-24), read from source on 2026-11-20. Watch for a beta.5 from `v0.31.x`. MSRV 1.86. It logs through `tracing` and depends on `web-time`.

## The event loop

- **`run_app(app)`** takes a `'static` handler by value. On native it blocks until `exit()`; on web it returns `Ok(())` at once.
- **Errors:** native `EventLoop::new` can fail (`Os`, `NotSupported`), and `run_app` returns `ExitFailure` on a lost display. On web only `new` can fail. A second `EventLoop` gives `RecreationAttempt`.
- **No exit callback:** shutdown is the handler's `Drop`.
- **No user events:** `EventLoopProxy::wake_up` only wakes, and wakes can merge. Data goes through GEEB's own channel.
- **One iteration:** `new_events`, `can_create_surfaces`, `proxy_wake_up`, window and device events, `RedrawRequested`, `about_to_wait`, then the wait.
- **Surfaces:** `can_create_surfaces` and `destroy_surfaces` can arrive back to back. On Android, every render surface must be dropped before `destroy_surfaces` returns.
- **`resumed` and `suspended`** fire only on web (bfcache) and Android (`onStart`/`onStop`).
- Use `ControlFlow::wait_duration`. The extensible enums are `#[non_exhaustive]`.

## Windows and events

- **Windows** are `Box<dyn Window>`; wrap in an `Arc` for wgpu.
- **Renames:** `SurfaceResized`, `surface_size`, `winit::monitor::Fullscreen`, unified pointer events.
- **Keys:** `keyboard-types` 0.8 `Code` for physical keys. "Super" is "Meta". Space is `Key::Character(" ")`.
- **Redraw pacing:** Wayland follows frame callbacks if `pre_present_notify` comes before the present; web follows `requestAnimationFrame`; Windows follows `WM_PAINT`.
  - Redraws stop for minimised Wayland windows. Hidden tabs throttle them: Firefox still ran about one a second (see [web.md](../notes/web.md)).
  - KWin keeps sending frame callbacks to covered windows (steady on NVIDIA, 14–46 ms on AMD at 240 Hz).
- **`Occluded`:** not sent on Wayland, Windows or Android. X11 sends it when fully obscured; web when hidden or scrolled away. GEEB doesn't stop redraws on it.

## Web

- **Append the canvas** with `WindowAttributesWeb::with_append(true)`; one outside the DOM is 0×0.
- **Sizes are exact device pixels** (`devicePixelContentBoxSize`). No `transform`, `border` or `padding` on the canvas.
- **Lifecycle:** `visibilitychange` sends `Occluded`, and so does scrolling out of view. A bfcache `pagehide` calls `suspended()`; any other `pagehide` exits and drops the handler.
- **Fullscreen** outside user activation fails silently.
- **`WaitUntil`** is a timer task separate from `requestAnimationFrame`, throttled to about 1 Hz in hidden tabs.

## Wayland and X11 pacing

- **Mesa 24.3+** uses `fifo-v1`, `commit-timing-v1` and `presentation-time` v2. KWin has `fifo-v1` from 6.4 and commit-timing from 6.8. With both, Fifo doesn't block forever on hidden windows.
- **With `fifo-v1`, the wait moves from present to acquire.** Time both.
- **NVIDIA 615** uses `fifo-v1` and commit-timing, aiming about two refreshes after the last presentation (about 33 ms at 60 Hz). **RADV** uses `fifo-v1` alone, with explicit sync.
- **Commit-timing can cost a whole refresh** when a client is a few ms late (`MESA_VK_WSI_DEBUG=nowlts` turns it off).
- **Native Wayland (KWin, NVIDIA 615, measured 2026-11-30):** frame callbacks pace the loop, not the acquire. In release, acquire takes about 17 µs and present about 60 µs; the rest of the interval passes in the event loop, waiting for the callback `pre_present_notify` asks for. A loop that isn't waiting still waits about 0.55–0.66 ms, the compositor turning the callback round. Frame latency 1 against 2 made no difference that matters.
- **XWayland:** presents ran faster than vsync while resizing; steady state was exact. Recreating a lost surface took over 50 ms. The acquire blocks for the rest of the refresh, and adaptive sync never engaged.
- **gamescope (nested, on its XWayland):** not paced by frames; the loop presents in bursts and blocks once per cycle. The cycle halved to 90 Hz on a 180 Hz display, cause unknown.
- **Open:** does KWin ever stop frame callbacks for a fully covered window?
