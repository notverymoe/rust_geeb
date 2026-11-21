# Android (milestones 6 and 7)

Researched 2026-11-20/21, with winit's mapping read from source.

## Versions and Play requirements

- **winit `=0.31.0-beta.4` with android-activity 0.6.1** (GameActivity 4.4.0, if GameActivity is chosen). android-activity 0.6.1 adds an optional `android_on_create` entry point, `run_on_java_main_thread()`, and a `'static` `asset_manager()`, which is the brief's `Apk` source.
- **Play:** targetSdk and compileSdk 36 (required since 2026-08-31; expect API 37 around August 2027), and minSdk 26 or higher. compileSdk 36 needs AGP 8.9.1+.
- **16 KB pages are required for updates from 2027-02-01.** Use NDK r28+, and check in CI that `llvm-readelf -l` shows a LOAD alignment of `0x4000`.
- **Tooling:** cargo-ndk plus a minimal Gradle project, as Bevy does. cargo-apk is deprecated, and xbuild is stale.
- **Android 16 (API 36):** edge-to-edge is mandatory, so place UI with `Window::safe_area` while the framebuffer fills the display. Predictive back is on (see below).

## How winit maps the lifecycle

| android-activity | winit |
|---|---|
| `Start` / `Stop` | `resumed()` / `suspended()` |
| `InitWindow` / `TerminateWindow` | `can_create_surfaces()` / `destroy_surfaces()` |
| `GainedFocus` / `LostFocus` | `WindowEvent::Focused` |
| `LowMemory` | `memory_warning()` |
| `Pause` / `Resume` | not exposed |
| `SaveState`, `Destroy` | ignored |

- **Keep the device across `destroy_surfaces`.** Drop the surface only.
- **Checkpoints:**
  - Send `Checkpoint(Suspending)` at the earliest signal: `Focused(false)` or `destroy_surfaces`, whichever comes first. Don't send `Suspended` on `Focused(false)`, because it also fires for dialogs and multi-window focus changes.
  - Send it again in `suspended()` (`onStop`), skipping the save if nothing changed.
- **The Java thread probably isn't held until the save finishes.** Google's glue releases `onPause` and `onStop` when the event is dequeued, not when it's handled (unverified for android-activity's copy). So the defensible claim is "the save starts before `onStop` returns". The process isn't killable until `onStop` returns, and in practice kills come much later. Keep saves small: temp file, `sync_all`, rename, sync the directory, well under 100 ms.
- **ANRs:** if Rust stops polling, the Java main thread waits forever. A frame blocked in acquire or present is therefore an ANR risk, and since acquire now comes before `tick`, the milestone 6 ANR check covers acquire too. winit ignoring `Destroy` caused an ANR on 0.30.13; check beta.4.
- **Recreation:** `android_main` can run again in a live process, and the second `EventLoop::new` fails with `RecreationAttempt` (winit #3325). Set `android:configChanges` broadly (orientation, screen size and layout, keyboard, UI mode), and on a second `android_main` (a static `AtomicBool`), log it and finish the Activity. Don't call `process::exit`.

## Input

- **Back:** with targetSdk 36, predictive back means `KEYCODE_BACK` isn't dispatched at all. Short term, set `android:enableOnBackInvokedCallback="false"` in the manifest. The proper fix is a JNI `OnBackInvokedCallback` in `platform/`, forwarded as `CloseRequested`. winit's `BrowserBack` key is only a fallback.
- **Pads:** winit marks every key event handled, reports buttons as `KeyboardInput` (the D-pad as arrows, face buttons as `Unidentified`), and **drops stick and trigger axes**. It also drains the input queue itself. The plan is a `platform/` crate with a small Java/Kotlin shim hooking `onGenericMotionEvent`: `AXIS_X`/`AXIS_Y`, `AXIS_Z`/`AXIS_RZ`, `AXIS_HAT_X`/`AXIS_HAT_Y`, and the triggers. Decide NativeActivity or GameActivity together with the Back and pad plans; both need a Java-side hook.

## Rendering

- **wgpu doesn't pre-rotate** (#3345), so `Suboptimal` arrives every frame in landscape. On Android, reconfigure only when the size changes.
- **Driver bugs against wgpu 29–30:**
  - Mali segfaults when a texture is a WGSL function parameter (#10186). **Don't pass textures as function parameters in GEEB's shaders.**
  - Mali G76: an `ERROR_FRAGMENTED_POOL` panic on 30.0.1 (#10263). Re-test after any wgpu upgrade.
  - Mali timeline semaphores leak until device loss after about 19 hours at 60 fps (PR #10840).
  - PowerVR: `configure` on resume can fail ("Failed to wait for GPU to come idle"). Wrap it in an error scope and retry.
- **Frame pacing:** there's no Swappy, and devices switch between 60, 90 and 120 Hz. Fifo plus measured `dt` stays the approach.

## Milestone 6 on-device checks

- Timestamps around Java `onPause` and `onStop`, and around the Rust save, on the chosen activity type.
- `adb shell am kill <pkg>` straight after backgrounding, then check the save.
- Rotate, toggle dark mode and change the font scale, with no `RecreationAttempt`.
- Back, then reopen from recents.
- Lock and unlock while rendering, with no ANR.
