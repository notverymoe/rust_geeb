# Gamepads: gilrs

**Checked:** 2026-11-21. **For:** input, which arrives after the milestones with the gamepad tester; Android in milestone 6. **Detail:** `detail/gamepads.md`.

- **Desktop:** gilrs 0.11.2 behind GEEB's gamepad backend trait. With no default features it needs `wgi` or `xinput` on Windows, and Linux probably needs the libudev headers. On Linux it reads evdev with udev, so the display server doesn't matter, and it uses SDL2 mappings (including Steam's `SDL_GAMECONTROLLERCONFIG`).
- **Triggers:** read both sources: the trigger is the larger of the button value and the axis remapped to 0..1, with GEEB's own threshold for the digital state. Pads without a mapping row put triggers on `LeftZ`/`RightZ`, which never send `ButtonPressed`.
- **Web:** consider a small direct `web-sys` backend instead of gilrs. It would handle Firefox's `mapping = ""` pads and triggers-as-buttons explicitly, and drop a dependency from the wasm build. Pads only appear after the first press.
- **Android:** gilrs has no backend there. The plan is the JNI shim in `android.md`.
- **Not SDL3:** it's the only single backend covering Windows, Linux and Android, but it brings a C toolchain and CMake, and doesn't help on wasm32-unknown-unknown.
