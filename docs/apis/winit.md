# winit

**Pinned:** `=0.31.0-beta.5` (2026-12-08), since 2026-12-13. Beta.4 was read from source on 2026-11-20; beta.5 from its changelog. Watch for the next release from `v0.31.x`. MSRV 1.86 at beta.4. It logs through `tracing` and depends on `web-time`.

**Patched** to upstream's master at the commit that merged the chord fix (winit PR #4884, `3bb3fa2`, 2026-12-28), which still says beta.5. The pin has to follow the patched commit's version: when an earlier one crossed the beta.5 bump, Cargo dropped the patch as unused and fell back to the registry's beta.4, without the fix and without an error. Drop the patch, and winit's line in `deny.toml`, for the first release that includes the fix.

**Beta.5's changes:** `run_app` takes `Box<dyn ApplicationHandler>`, the one change GEEB's code needs. `RgbaIcon::new` and `CustomCursorSource::from_rgba` accept valid buffers again, so window icons and custom cursors work. The rest is Wayland child and dialog windows, event loop extension methods, and macOS and Windows fixes; nothing on web, the grab, mouse buttons or keys.

**Master since beta.5, in the patched commit** (from its diff, 2026-12-28):

- **Input events carry a time:** `event_time: Option<EventTime>` on the key, pointer, wheel and gesture window events (winit PR #4696), so a pattern that lists every field has to name it. It has no fixed origin, so it only compares with other event times from the same event loop, and times from different devices aren't ordered. Wayland's key repeats are estimates. Device events have none. GEEB ignores it.
- **`PointerMoved` has a `history`** of the samples coalesced into it, on web, Android and iOS. Web used to send each as its own event. GEEB doesn't use `PointerMoved`; raw motion comes through `DeviceEvent::PointerMotion`, which still sends one event per coalesced sample.
- **Fixes:** Wayland size hints and resize increments, and activation tokens that didn't raise their window, a panic on X11 after a window is destroyed, X11 composition cancelled by Escape, and on Windows a panic on dead keys and another program's `WM_CLOSE` breaking `wake_up`.

## The event loop

- **`run_app(app)`** takes a boxed `'static` handler. On native it blocks until `exit()`; on web it returns `Ok(())` at once.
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
- **Synthetic keys:** X11 and Windows only, by the source. On X11 (XWayland, KWin, 2026-12-06, the patched winit), focus loss sent no release for a held key, and focus gain sent a press for it; a stray unflagged repeat seemed to follow. The source confirms it: X11's repeat detection tracks the last key pressed while focused, so the first autorepeat of a key held through a refocus arrives as an unflagged press. A later run (2026-12-07, also XWayland on KWin) held a key through an alt-tab refocus and got no synthetic press. The first run came back by a click, so it may depend on how focus returns, if KWin's switcher doesn't report keys held through it. Native Xorg is untested. Windows is unverified. Wayland and web send neither, and Wayland ignores the keys held on entry and cancels client-side repeat, so a key held through a refocus sends nothing there until it's released. GEEB passes them through, since they keep its tracked key state right ([input.md](../design/input.md)).
- **Focus at startup:** Wayland and web send `Focused(true)`; X11 (XWayland) sends `false` then `true`.
- **Compositor shortcuts:** KWin takes a shortcut's final key, so the window sees its modifiers go down (Meta+Shift+Q logged Meta and Shift, never Q), and no release if the shortcut takes focus away. Natively, KWin's alt-tab reaches the window as nothing at all.
- **X11 logs three `ERROR`s at startup** from `data_transfer` when PRIMARY, SECONDARY or CLIPBOARD has no owner (the patched winit; beta.4 unchecked).
- **Raw motion:** `DeviceEvent::PointerMotion`, unaccelerated, on X11, Wayland (relative-pointer), Windows and web (raw only under `CursorGrabMode::Locked`). Not on Android. X11, Windows and web only send it while the window is focused, by winit's default (`DeviceEvents::WhenFocused`). Wayland has no such filter, so ignoring unfocused input has to cover motion. A slow and a fast sweep over the same distance turned the same on Wayland and XWayland (2026-12-10).
- **Pointer grab** (the patched winit, read 2026-12-10): `set_cursor_grab` reports no grab events on any platform, and doesn't hide the cursor.
  - **Wayland:** `Locked` and `Confined`. The lock is `Persistent`, so the compositor reactivates it whenever the pointer re-enters the surface, until winit is told `None`.
  - **X11:** `Confined` only (an `XGrabPointer` confined to the window); `Locked` is `NotSupported`. It fails while another client holds a grab.
  - **Web:** `Locked` only. It returns `Ok` at once; the request resolves later, and a rejection is only logged. Loss (Esc, focus) sends nothing, so `pointerlockchange` has to be watched directly.
  - **Android:** `NotSupported`. Windows unchecked.
  - **gamescope** (source read 2026-12-10): children get only its Xwayland, so winit runs on X11 there. Nested, it locks the host pointer (relative mode) only while the focused window's X cursor image is fully transparent and Xwayland holds a pointer constraint for it; otherwise the host pointer is absolute and can leave the window. A confining X grab becomes that constraint (Xwayland upgrades it to a lock when the X cursor is null, as XFixes hiding makes it, but winit hides with a blank pixmap cursor, so it stays a confine, which still counts). A game that hides its cursor without grabbing gets no relative mode, which is why games differ. `--force-grab-cursor` locks always; an app ID list opts games out. Embedded (no host), the pointer is always relative. Windowed and nested, gamescope never sends a focus loss, so once a click takes GEEB's grab, alt-tab away and back keeps it (2026-12-10).
- **`fullscreen()`** (read 2026-12-10): Wayland reports the compositor's last configure, and window creation waits for the first one, so it's accurate as soon as the window exists. X11 reports the requested state until one is confirmed. Web reports whether the canvas is fullscreen right now, which it never is at boot.
- **Raw motion's source:** X11 reads XI2's `raw_values` and Wayland the relative pointer's `dx_unaccel`, both before acceleration. On web, pointer lock asks for `unadjustedMovement` only where `requestPointerLock` returns a promise, and never on Chrome for Linux (a Chromium bug). Chromium's `movementX` is taken as physical pixels and Gecko's as logical pixels scaled by the device pixel ratio, so mouse sensitivity may differ between them above a ratio of 1.
- **Wheel:** use `WindowEvent::MouseWheel`. Wayland sends no `DeviceEvent::MouseWheel`, and the X11 and Windows device wheels only give lines, never touchpad pixels.
- **Pointer buttons:** a mouse is always `primary`; `ButtonSource` separates mouse, touch and pen.
- **Redraw pacing:** Wayland follows frame callbacks if `pre_present_notify` comes before the present; web follows `requestAnimationFrame`; Windows follows `WM_PAINT`.
  - Redraws stop for minimised Wayland windows. Hidden tabs throttle them: Firefox still ran about one a second (see [web.md](../notes/web.md)).
  - KWin keeps sending frame callbacks to covered windows (steady on NVIDIA, 14–46 ms on AMD at 240 Hz).
- **`Occluded`:** not sent on Wayland, Windows or Android. X11 sends it when fully obscured; web when hidden or scrolled away. GEEB doesn't stop redraws on it.

## Web

- **Append the canvas** with `WindowAttributesWeb::with_append(true)`; one outside the DOM is 0×0.
- **Sizes are exact device pixels** (`devicePixelContentBoxSize`). No `transform`, `border` or `padding` on the canvas.
- **Lifecycle:** `visibilitychange` sends `Occluded`, and so does scrolling out of view. A bfcache `pagehide` calls `suspended()`; any other `pagehide` exits and drops the handler.
- **Fullscreen** outside user activation fails silently.
- **Pointer lock fails in Firefox on Wayland** (Firefox 152+, KWin, 2026-12-10; winit issue #4831, with no fix or linked PR as of 2026-12-13). Firefox now returns a promise, so winit asks for `unadjustedMovement`; Firefox rejects it with `NotSupportedError`, and winit only logs the rejection and never retries without it. A click never takes the grab there. The fix is a retry without the option on `NotSupportedError`. GEEB waits for it upstream; meanwhile a refused lock counts as the grab while a pad is connected, so a pad still drives the game ([input.md](../design/input.md), "Focus and the grab").
- **Chorded mouse buttons report the wrong state** (beta.4 and master, 2026-12-05; correct in 0.30, which converted the `MouseButton` to its bit first; the regression came with tablet input support, winit PR #4318, in every 0.31 beta). Reported as winit issue #4883, and fixed on master (above), with which chords report correctly. A press or release while another button is held comes as a `pointermove`, and winit tests `buttons` (a bitmask: left 1, right 2, middle 4, back 8, forward 16) against the button's *index* (left 0, middle 1, right 2, back 3, forward 4) as if it were a bit. Left always reads pressed, middle reads left's bit, back reads left and right, forward reads middle's bit; only right is right. Window and device events alike. Confirmed against the raw pointer events: the browser clears left's bit on its release, and winit's test still reads it as pressed.
- **Wheel deltas** are the DOM's negated, so signs match native. Pixel deltas are scaled by the device pixel ratio.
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
