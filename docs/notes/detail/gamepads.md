# Gamepads: gilrs (detail)

Researched 2026-11-21.

## gilrs

- **gilrs 0.11.2** (2026-05-30), gilrs-core 0.6.8, hosted on GitLab. Releases are slow but continuing. The MSRV is 1.84.
- **Linux:** evdev through `/dev/input/event*`, with udev for enumeration and hotplug. What matters is read permission on the event nodes (logind ACLs on desktop distros); Flatpak needs `--device=input` or `--device=all` (unverified). libudev may come in through `libudev-sys`, which links a C library (unverified).
- **Windows:** Windows.Gaming.Input by default, XInput optional. One fork reports a WGI scaling bug where an analog trigger mapped to a button rests at 0.5, right on the threshold. Test triggers on Windows.
- **Web:** gilrs-core polls `navigator.getGamepads()`. It has panicked when `getGamepads` was missing, as in Firefox in a non-secure context, so serve development builds from localhost or HTTPS.
- **Android:** no backend.

## The web Gamepad API

- **The "standard" mapping:**
  - buttons 0–3 are the face buttons, 4–5 the bumpers, and 6–7 the triggers, as buttons with an analog `value`;
  - buttons 8–9 are select and start, 10–11 the stick clicks, 12–15 the d-pad, and 16 home;
  - axes 0–3 are the sticks.
- **`mapping = ""`** means a device-specific layout, with indices that differ between browsers.
  - Firefox on Linux has its own evdev backend. It remaps ABS_Z/ABS_RZ to the trigger buttons only for pads its heuristic calls standard.
- **Connection:** a pad appears only after a press while the page is visible, so `gamepadconnected` arrives on the first press, not on plugging in.
- **IDs:** browser index slots are reused. Never persist pad IDs across sessions.
- **Rumble:** through `vibrationActuator`, which Chrome supports. Firefox is unverified.
- **User activation:** Chrome counts a press past 75% as a gesture; Firefox doesn't (see `../web.md`).

## Alternatives

| Option | Platforms | Cost |
|---|---|---|
| gilrs 0.11.2 | Windows, Linux, web | Pure Rust, apart from libudev on Linux |
| SDL3 gamepad subsystem | Windows, Linux, Android; web only through Emscripten | CMake, a C compiler, and a large C surface |
| Raw `web-sys` Gamepad API | Web | About 300 lines of GEEB code, with full control |
| A JNI `InputDevice`/`MotionEvent` shim | Android | GEEB's own code in `platform/` (the plan) |

## Open

- With each dev pad, compare Firefox Nightly and Chrome on Arch/KWin: the `mapping` value, trigger indices and values, connection timing, and gilrs' reconnect IDs.
- Do triggers rest at 0 or 0.5 under WGI on Windows?
- Is `libudev-sys` in the Linux tree, and can it be avoided?
