# Gamepads: gilrs

**Checked:** 2026-11-21; the dependency tree on 2026-12-03; hotplug on 2026-12-04; events on 2026-12-05; in both browsers on 2026-12-05/06; through B1's manual tests to 2026-12-10. The test pad throughout was an 8BitDo Pro 2 in XInput mode (Microsoft's 045E:028E, so xpad drives it as a 360 pad).

## gilrs

- **0.11.2** (2026-05-30), on GitLab, with slow but steady releases. MSRV 1.84.
- **Behind GEEB's backend boundary** ([input.md](../design/input.md)). With no default features it needs `wgi` or `xinput` on Windows.
- **Linux:** evdev with udev, so the display server doesn't matter. Read permission comes from logind ACLs; Flatpak needs `--device=input`. SDL2 mappings, including Steam's `SDL_GAMECONTROLLERCONFIG`.
- **Windows:** WGI by default. One report has an analog trigger resting at 0.5, on the threshold, so test triggers there.
- **Web:** polls `navigator.getGamepads()`. It has panicked where that's missing (insecure contexts), so serve from localhost or HTTPS.
- **Android:** no backend. gilrs-core falls back to a no-op backend with no dependencies, so it needs no target gate (seen in the tree; not compiled, since the target isn't installed). An unsafe crate reads pads through JNI ([android.md](../notes/android.md)).

## The dependency tree

- **New crates:** gilrs, gilrs-core, fnv, uuid and vec_map everywhere; inotify, inotify-sys, libudev-sys and nix on Linux; the `windows` crates behind `wgi` on Windows. No duplicates, and `cargo-deny` passes.
- **Web** adds only gilrs's own five crates. It shares `wasm-bindgen`, `js-sys` and `web-sys` with `geeb`.
- **libudev-sys** (0.1.4, from 2017, a thin FFI binding) links libudev dynamically. Its build script finds it through pkg-config and compiles a probe with `rustc` to detect hwdb support. Building therefore needs libudev's pkg-config file (systemd-libs on Arch, `libudev-dev` on Ubuntu), and binaries need `libudev.so.1` at runtime, which systemd and eudev both provide.
- **nix** comes with a `cfg_aliases` build script, and is used for the evdev ioctls.
- **Triggers:** Xbox-style pads without a mapping row put them on `LeftZ`/`RightZ` axes ("Events" below), which never send `ButtonPressed`; mapped pads report analog buttons. GEEB reads both.

## Events

From gilrs 0.11.2's source (2026-12-05).

- **Default filters:** `Gilrs::new()` runs every event through `axis_dpad_to_button` (hat d-pads become d-pad buttons), `Jitter` (drops tiny axis changes) and `deadzone`. The deadzone filter zeroes a stick below the device's own reported threshold, using both of the stick's axes. GEEB applies its own radial deadzone, so building with `with_default_filters(false)` and applying the first two filters by hand avoids a second one.
- **Filtering by hand needs `set_update_state(false)`,** then `update` called on each filtered event, as the default chain does. Otherwise the cache is updated from the raw hat axis before the d-pad filter runs, and the filter, which decides releases from the cached buttons, never releases. `Jitter` also compares with the cache, so it runs before `update`.
- **Pads seen twice on Windows:** WGI lists pads in `new()` and also subscribes to `RawGameControllerAdded`. Whether that fires again for a listed pad is unverified, so the backend drops a `Connected` for a pad it already reported.
- **Pads present at startup** are set up without a `Connected` event, so the backend lists `gamepads()` itself.
- **IDs** convert to `usize` through `From`. They're dense from 0 in practice, but undocumented, so GEEB doesn't rely on it.
- **Pad names:** `name()` returns the SDL mapping's name when there is one (the test pad, which claims a 360 pad's IDs, is "XInput Adapter"), and `os_name()` the device's own ("Microsoft X-Box 360 pad"). GEEB uses `os_name()`. The name differs by platform: natively and in Firefox it's the 360 pad its IDs claim, and in Chrome its own USB product string, with Chrome's standard-mapping suffix.
- **Resting values:** sticks rest at about one step off zero (3e-5) on some axes, with an asymmetric range (−1.0 one way, 0.99997 the other); triggers rest at exactly 0 and reach 1.0 in steps of 1/255. Both sit inside GEEB's deadzones.
- **The guide button** arrives natively as `Mode` (X11; untried on Wayland and web). GEEB leaves it to the OS or Steam.
- **Unplugging logs an `ERROR`** from gilrs's force-feedback code writing to the removed device (`ENODEV`). It's noise; the replug reconnects.
- **Stick y is positive up.** gilrs negates the y axes on platforms whose raw axis points down, such as evdev, so pushing up gives positive y everywhere. Confirmed natively and in both browsers (2026-12-07).
- **Button names:** gilrs's `LeftTrigger` and `RightTrigger` are the shoulders; the analog triggers are `LeftTrigger2` and `RightTrigger2`, whose values come in `ButtonChanged`. Each stick axis arrives as its own `AxisChanged`.
- **Value ranges:** every axis is scaled from the device's minimum and maximum to −1 to 1, and analog buttons to 0 to 1. So a trigger on `LeftZ`/`RightZ` rests at −1 and reads 1 fully pulled, and needs (v + 1) ÷ 2.
- **`LeftZ`/`RightZ` are evdev's `ABS_Z`/`ABS_RZ`.** Xbox-style drivers put the triggers there, but many generic HID pads put the right stick there instead, which is the ambiguity SDL's mapping rows resolve. On an unmapped pad they can't be told apart.

## Hotplug and reconnects

From gilrs-core 0.6.8's source (2026-12-04). gilrs never frees a `GamepadId`: a disconnected pad keeps its slot, and a reconnect either reuses a slot or appends one.

- **Linux:** a new device reuses the first disconnected slot with the same UUID. The UUID is built from the bus type, vendor, product and version, so the same pad replugged gets its old ID back. Switching between USB and Bluetooth changes the bus, so it gets a new ID. Two identical pads that are both unplugged can swap IDs.
- **Windows (WGI):** slots are matched by `NonRoamableId`, which is per device and per machine, so a pad always gets its old ID back, even beside an identical one.
- **Web:** slots are matched by the Gamepad API's `index` alone. The spec gives a new connection the lowest unused index, and a connected pad keeps its index when another disconnects. So a lone pad replugged gets its old ID, but any pad that takes a freed index inherits the ID of whichever pad held it. The spec forbids serials and Bluetooth addresses in `id`, so two pads of the same model can't be told apart. Once the page has seen a gamepad gesture, the spec exposes newly connected pads immediately, with no second press needed (seen for a replugged pad in both browsers, below).
- **Vendor and product IDs** are available on every backend. On web, gilrs parses them from `id`, since Firefox and Chrome format it differently, and they're `None` if neither format matches. It parses them once for each slot: a different pad that takes a freed index keeps reporting the old pad's name, vendor and product (gilrs-core 0.6.8's source, 2026-12-28).
- **No releases on disconnect:** the backends send only `Disconnected`, with no button-up or axis-zero events. A held button stays down unless the front end releases it. On reconnect gilrs rebuilds the pad's state, and an input already held is reported only once it changes.

## The web Gamepad API

- **The standard mapping:** buttons 0–3 face, 4–5 bumpers, 6–7 analog triggers, 8–9 select and start, 10–11 stick clicks, 12–15 the d-pad, 16 home; axes 0–3 are the sticks.
- **`mapping = ""`** means a device-specific layout that differs between browsers. Firefox on Linux remaps triggers only for pads it judges standard.
- **A pad appears only after a press** while the page is visible, and that press is lost: in both browsers the first event after `Connected` was its release.
- **A replugged pad reappears without a press** in both browsers, once the page has seen one, and takes its old index back (ID 0 again).
- **No UUID on web:** gilrs warns that no mapping matches the zero UUID and uses its default mapping. With the 8BitDo Pro 2 in XInput mode, every input still arrived named correctly in both browsers, triggers as analog buttons from 0 to 1.
- **Index slots are reused** ("Hotplug and reconnects" above), so never persist pad IDs.
- **Rumble** goes through `vibrationActuator` in Chrome; Firefox is unverified.
- **A direct `web-sys` backend** (about 300 lines) was weighed and not taken (2026-12-06): gilrs handled the test pad in both browsers with no Firefox quirks seen, and B1a's input code, gilrs included, added about 33 KiB gzipped to each cart.
- **Pads keep reporting while the page is unfocused,** as long as it's visible.

## Not SDL3

It's the only single backend for Windows, Linux and Android, but it brings CMake and a C toolchain, and doesn't help on wasm32-unknown-unknown.

## Open

- In the browsers: Firefox's `mapping` value (gilrs doesn't log it).
- Under Steam Input, does the virtual pad Steam presents disconnect with the physical one, or stay connected and go quiet?
- Do any pads other than the 8BitDo (mapped natively, nothing on `LeftZ`/`RightZ`) arrive unmapped, and if so, are their `LeftZ`/`RightZ` triggers or a right stick?
- Do triggers rest at 0 or 0.5 under WGI?
