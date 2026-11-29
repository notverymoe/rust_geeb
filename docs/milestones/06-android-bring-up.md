# Milestone 6: Android bring-up

**Question:** does the runtime run on a device, and what does Android's lifecycle look like from inside it?

**Status:** not started.

**Builds on:** 1, 3.

How to build and package for Android (the tooling, and NativeActivity or GameActivity through `android-activity`) is decided when we get here. The activity choice also decides how the later gamepad backend receives events, so make it with the gamepad-axis plan in view, even though input itself waits.

**Dependencies:** decided along with the packaging approach. Known constraints: android-activity 0.6.1 with the winit pin; targetSdk and compileSdk 36 (Google Play's requirement since 2026-08-31), minSdk 26 or higher; NDK r28 or newer, for the 16 KB page alignment that updates need from 2027-02-01 (CI checks the LOAD alignment). Research input: `../notes/android.md`.

## Done when

- A build deploys to a device and runs the runtime from milestones 1 and 2. The surface is created on resume, destroyed on suspend and recreated afterwards, with GPU resources surviving, and the framebuffer is letterboxed at a phone aspect ratio.
- The manifest sets the Back opt-out and broad `configChanges`.
- There's a plan for winit's `RecreationAttempt`: `android_main` can run again in a live process when the activity reopens, and the second `EventLoop::new` fails (winit #3325). *(From milestone 1, 2026-11-24.)*
- Milestone 3's timing cart runs on the device, and its frame intervals are recorded alongside desktop and web.
- The device's Vulkan extensions are logged, including `VK_EXT_present_timing` (Android 17 and later) and `VK_GOOGLE_display_timing`, as input to `later-decisions.md` D18. If milestone 3 adopted an idle tick cadence, its battery cost while the app is stopped is checked here. *(From milestone 3, 2026-11-29.)*
- The order of winit's lifecycle callbacks on suspend, resume and Back is logged, as input to milestone 7. Timestamps compare when a save starts and finishes with Java's `onPause` and `onStop`.
- A frame blocked in acquire or present doesn't cause an ANR. Acquire comes before `tick`, so a block there holds the main thread as long as one in present. *(Acquire added from milestone 1, 2026-11-25.)*
- CI checks the Android target from here on, so it keeps building.
- GEEB's log level has an Android source. There are no environment variables or URL parameters there, so it comes from something else, such as a system property or a manifest flag, behind the same `requested_level` function in `geeb`'s logger that reads `GEEB_LOG` on native and `geeb_log` on web. *(From milestone 2, 2026-11-29.)*

Input and audio on the device aren't part of this milestone. Audio gets checked during milestone 10, and input arrives with the gamepad tester (`carts.md`).
