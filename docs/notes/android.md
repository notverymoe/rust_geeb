# Android

**Checked:** 2026-11-20/21, with winit's mapping read from source. **For:** after Blackout. **Scope:** compliant Vulkan drivers only, Snapdragon (Adreno) first.

## Versions and Play

- **winit `=0.31.0-beta.5`** with android-activity 0.6.1 (GameActivity 4.4.0 if chosen). 0.6.1 adds `android_on_create`, `run_on_java_main_thread()` and a `'static` `asset_manager()`.
- **Play:** targetSdk and compileSdk 36 (API 37 expected around August 2027), minSdk 26+, AGP 8.9.1+.
- **16 KB pages** are required for updates from 2027-02-01. NDK r28+, and CI checks a `0x4000` LOAD alignment.
- **Tooling:** cargo-ndk and a minimal Gradle project. cargo-apk is deprecated; xbuild is stale.
- **API 36:** edge-to-edge is mandatory, so place UI with `Window::safe_area`.

## The lifecycle

| android-activity | winit |
|---|---|
| `Start` / `Stop` | `resumed()` / `suspended()` |
| `InitWindow` / `TerminateWindow` | `can_create_surfaces()` / `destroy_surfaces()` |
| `GainedFocus` / `LostFocus` | `Focused` |
| `LowMemory` | `memory_warning()` |
| `Pause` / `Resume` | not exposed |
| `SaveState`, `Destroy` | ignored |

- **Keep the device** across `destroy_surfaces`.
- **Checkpoints:** the design is in [loop.md](../design/loop.md). The facts behind it follow.
- **Saves only start before `onStop` returns:** the glue probably releases Java when an event is dequeued, not handled. Keep saves well under 100 ms (temp file, `sync_all`, rename, sync the directory).
- **ANRs:** a frame blocked in acquire or present blocks the Java thread. winit ignoring `Destroy` caused one on 0.30.13; check beta.5.
- **Recreation:** a second `android_main` in a live process gets `RecreationAttempt`. Set `configChanges` broadly; on a second entry, log it and finish the Activity, never `process::exit`.

## Input

- **Back:** with targetSdk 36, predictive back stops `KEYCODE_BACK` being sent. Short term, the manifest opt-out `enableOnBackInvokedCallback="false"`; properly, a JNI `OnBackInvokedCallback` sending `CloseRequested`.
- **The grab:** winit's grab is `NotSupported` here, and the game counts as focused only while grabbed ([input.md](../design/input.md)), so `geeb` has to report the grab held while the app is open, or no input ever reaches a cart.
- **Pads:** winit marks every key handled, sends buttons as keys (face buttons as `Unidentified`) and drops stick and trigger axes. An unsafe crate with a Java shim on `onGenericMotionEvent` reads `AXIS_X/Y`, `Z/RZ`, `HAT_X/Y` and the triggers. Choose NativeActivity or GameActivity with this and Back in mind.

## Rendering

- **wgpu doesn't pre-rotate,** so `Suboptimal` comes every frame in landscape. Reconfigure only on a size change.
- **Pacing:** no Swappy, and refresh rates switch between 60, 90 and 120 Hz. Fifo with measured `dt`.
- **Off-target driver bugs (reference):** Mali segfaults on textures passed as WGSL function parameters (#10186), a Mali G76 `ERROR_FRAGMENTED_POOL` panic (#10263), Mali timeline semaphores leaking (#10840), and a PowerVR `configure` failing on resume.

## On-device checks

- Timestamps around `onPause`, `onStop` and the save.
- `adb shell am kill <pkg>` after backgrounding, then check the save.
- Rotation, dark mode and font scale cause no `RecreationAttempt`.
- Back, then reopen from recents.
- Lock and unlock while rendering, with no ANR.
- Log the Vulkan extensions (`VK_EXT_present_timing`, `VK_GOOGLE_display_timing`) and adapter limits.
