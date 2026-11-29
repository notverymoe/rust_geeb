# winit

**Pinned:** `=0.31.0-beta.4` (tagged 2026-10-24), read from source on 2026-11-20. As of 2026-11-13, master had nothing in the event loop, lifecycle or `ApplicationHandler` worth moving for. Watch for a beta.5 from `v0.31.x`. The MSRV is 1.86. winit logs through `tracing`, and depends on `web-time`.

## The event loop

- **`run_app(app)` takes the handler by value,** and it must be `'static`. It's dropped when the loop ends. On native it blocks until `exit()`. On web it registers the handler and returns `Ok(())` straight away.
- **Errors:**
  - On native, `EventLoop::new` can fail (`Os`, `NotSupported`), and `run_app` returns `ExitFailure(code)` when the display connection fails.
  - On web, only `EventLoop::new` can fail. Nothing reports a loop error later.
  - There can only be one `EventLoop` per process; a second gives `RecreationAttempt`. It must be created on the main thread.
- **There's no exit callback.** Shutdown is the handler's `Drop`. `exiting()` only says whether `exit()` was called.
- **There are no user events.** `EventLoopProxy::wake_up` only wakes the loop, and wake-ups can merge. Data goes through GEEB's own channel, drained in `proxy_wake_up`.
- **One iteration:** `new_events`, `can_create_surfaces` (on `Init`), `proxy_wake_up`, window and device events, `RedrawRequested`, `about_to_wait`, then a wait according to `ControlFlow`.
- **Surfaces:** `can_create_surfaces` and `destroy_surfaces` can arrive back to back, and only Android really cycles them. On Android, every render surface has to be dropped before `destroy_surfaces` returns.
- **`resumed` and `suspended`** only fire on web (bfcache `pageshow` and `pagehide`) and Android (`onStart` and `onStop`).
- **`ControlFlow::wait_duration`** avoids `Instant` overflow.
- **The extensible enums are `#[non_exhaustive]`,** so every `match` on them needs a wildcard arm.

## Windows and events

- **Windows are `Box<dyn Window>`.** For wgpu, wrap the box in an `Arc`.
- **Renames since 0.30:** `SurfaceResized(PhysicalSize<u32>)`, `surface_size`, `winit::monitor::Fullscreen`, and unified pointer events.
- **Keys:** `keyboard-types` 0.8 `Code` gives physical keys. "Super" is now "Meta". There's no `NamedKey::Space`; match `Key::Character(" ")` instead.
- **Redraw pacing:** on Wayland, `RedrawRequested` follows frame callbacks if `pre_present_notify` is called before presenting; on web it follows `requestAnimationFrame`; on Windows, `WM_PAINT`. Redraws stop in hidden tabs and for hidden or minimised Wayland windows. That's why the fallback tick exists. *(Measured 2026-11-25, KWin on NVIDIA: a minimised window stops getting frame callbacks, but a window covered by another one keeps getting them at the full refresh rate; see `../adapter-diagnostics-notes.md`.)*

## X11 under XWayland

- **Presents ran faster than vsync during resizes** (milestone 2b, 2026-11-29). While the window was being resized, present intervals dropped as short as 0.2 ms. Left alone, it presented at exactly 60 Hz. One theory is pacing to the 180 Hz monitor instead: the second run fits it, the first doesn't. Steady-state pacing is correct, so this is a note, not a bug.
  - **To test:** turn on `SOAK_LOG_ALL` and look at how the intervals are spread, or set the 180 Hz monitor to 60 Hz and repeat.

## Web

- **The canvas isn't in the page** unless `WindowAttributesWeb::with_append(true)` is used. A canvas outside the DOM reports 0×0.
- **Sizes are exact device pixels** (a `ResizeObserver` with `devicePixelContentBoxSize`). Don't put `transform`, `border` or `padding` on the canvas. winit doesn't set the canvas's backing size.
- **Lifecycle:**
  - `visibilitychange` sends `Occluded(hidden)`. So does the canvas scrolling out of view, which is why GEEB reads `document.hidden` itself.
  - A bfcache `pagehide` calls `suspended()`.
  - Any other `pagehide` calls `exit()` and drops the handler.
- **Fullscreen** calls `requestFullscreen()` and ignores a rejection, so a request outside user activation silently fails.
- **`ControlFlow::WaitUntil`** runs as a separate timer task (the Prioritized Task Scheduling API, falling back to `setTimeout`), independent of `requestAnimationFrame`. Browsers throttle it in hidden tabs, to about once a second.

## Android

The event mapping is in `android.md`.

## Wayland frame pacing (input for milestone 3, researched 2026-11-21)

- **Mesa 24.3+ uses `fifo-v1`, `commit-timing-v1` and `presentation-time` v2.** KWin has `fifo-v1` from Plasma 6.4 and commit-timing from 6.8. With both, Fifo no longer blocks forever on hidden windows. NVIDIA 615.78.08 uses `fifo-v1` and commit-timing too, aiming its commits about two refreshes after the last presentation (seen with `WAYLAND_DEBUG=1`, 2026-11-25).
- **With `fifo-v1`, the wait moves from present to acquire.** Time both `get_current_texture` and `present`.
- **Commit-timing can cost a whole refresh** when the client runs a few ms late. `MESA_VK_WSI_DEBUG=nowlts` turns Mesa's use of it off, for comparison.
- **Stacked throttles** (frame callbacks plus WSI blocking) have collapsed Fifo to a third of the refresh rate in one report.
- **Plans:**
  - Log the acquire and present times, redraw gaps, `dt`, the present mode, and the compositor, driver and Mesa versions. A `wl_registry` dump of the advertised protocols would need the Wayland `platform/` crate.
  - ~~Treat acquire plus present, or a redraw gap, above max(4 × the period, 250 ms) as a stall: don't feed it to `dt` smoothing.~~ Superseded: milestone 3a logs a stall above `max_dt`, and `dt` has no smoothing (milestone 3's D4).
  - The test matrix: KWin 6.8 with commit-timing on and off; AMD with Mesa 26.2, and NVIDIA 595; 60 Hz and 144 Hz; VRR on and off; windowed, hidden, minimised and occluded.
  - Keep Fifo. Mailbox isn't a Wayland fix.
  - ~~With VRR on, intervals vary continuously, so `dt` smoothing's snap to a refresh period must be able to give up.~~ Moot while `dt` stays raw (milestone 3's D4); `later-decisions.md` D17 keeps the rule for a revisit.
  - ~~Stop requesting redraws while occluded.~~ Dropped 2026-12-01 (milestone 3a): winit doesn't send `Occluded` on Wayland, Windows or Android, and KWin keeps frame callbacks going to covered windows, so GEEB renders while covered.
- **`Occluded` in beta.4** (checked in the source, 2026-12-01): `winit-core`'s docs list it as unsupported on Android, Wayland, Windows and Orbital, and `winit-wayland` has no sender (0.29 added one from xdg-shell's `suspended` state, then disabled it). X11 sends it from `VisibilityNotify` when fully obscured, and web as above. The Windows and Android backends weren't checked beyond the docs.
- **Open:** does KWin ever stop frame callbacks for a fully covered window? NVIDIA's WSI didn't block when hidden, but only because GEEB never reached it: winit held the redraws.
