# Gamepads: gilrs

**Checked:** 2026-11-21. **For:** B1.

## gilrs

- **0.11.2** (2026-05-30), on GitLab, with slow but steady releases. MSRV 1.84.
- **Behind GEEB's backend boundary** ([input.md](../design/input.md)). With no default features it needs `wgi` or `xinput` on Windows.
- **Linux:** evdev with udev, so the display server doesn't matter. Read permission comes from logind ACLs; Flatpak needs `--device=input`. `libudev-sys` may link libudev (unverified). SDL2 mappings, including Steam's `SDL_GAMECONTROLLERCONFIG`.
- **Windows:** WGI by default. One report has an analog trigger resting at 0.5, on the threshold, so test triggers there.
- **Web:** polls `navigator.getGamepads()`. It has panicked where that's missing (insecure contexts), so serve from localhost or HTTPS.
- **Android:** no backend. An unsafe crate reads pads through JNI ([android.md](../notes/android.md)).
- **Triggers:** pads without a mapping row put them on `LeftZ`/`RightZ` axes, which never send `ButtonPressed`; mapped pads report analog buttons. GEEB reads both.

## The web Gamepad API

- **The standard mapping:** buttons 0–3 face, 4–5 bumpers, 6–7 analog triggers, 8–9 select and start, 10–11 stick clicks, 12–15 the d-pad, 16 home; axes 0–3 are the sticks.
- **`mapping = ""`** means a device-specific layout that differs between browsers. Firefox on Linux remaps triggers only for pads it judges standard.
- **A pad appears only after a press** while the page is visible.
- **Index slots are reused,** so never persist pad IDs.
- **Rumble** goes through `vibrationActuator` in Chrome; Firefox is unverified.
- **A direct `web-sys` backend** (about 300 lines) is an option: explicit handling of Firefox's quirks, and one dependency fewer on wasm.

## Not SDL3

It's the only single backend for Windows, Linux and Android, but it brings CMake and a C toolchain, and doesn't help on wasm32-unknown-unknown.

## Open

- With each pad, compare Firefox and Chrome on Linux: `mapping`, trigger indices and values, connection timing, reconnect IDs.
- Does gilrs apply its own deadzone?
- Do triggers rest at 0 or 0.5 under WGI?
- Is `libudev-sys` in the Linux tree?
