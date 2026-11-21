# Milestone 10: audio on web

**Question:** does Kira work in the browser, and do gesture rules (autoplay, fullscreen) shape the API?

**Status:** not started.

**Builds on:** 1, with milestone 8's size baseline. It relies on milestone 1's runtime for the user gesture browsers require before audio.

**Dependencies:** kira (no defaults; `cpal`, `ogg`, `vorbis`, plus `cpal-realtime` on Windows and Android only), which pulls in cpal, Symphonia, glam, mint and `pastey` (a proc macro). Linux needs the alsa-lib headers. Research input: `../notes/audio.md`.

**Before starting:** decide whether GEEB owns a `kira::backend::Backend` around cpal, about 150–300 lines. Kira's default backend can't pause the stream, starts it inside `AudioManager::new` (so on web a manager created before the gesture never resumes), ignores stream errors on web, and `unwrap`s a failed restart on its own thread. GEEB's backend would pause and resume on `Suspended`/`Resumed` and Android's `onStop`, start after the web gesture, and reopen the stream on errors. *(From the first review, 2026-11-21.)*

## Done when

- Audio plays after the first click. Find out whether the manager can be created before the gesture and resumed, or must be deferred; if deferred, GEEB has to queue commands until audio is ready.
- Whether a gamepad press unlocks audio is checked in Firefox and Chrome. If it doesn't, as the open browser bugs suggest, the design of the web start gate (the brief's "Browsers") is settled here.
- Fullscreen requested through a control action, in the frame after a key press, works in Firefox and Chrome. If the user activation has expired by the time GEEB applies the action, GEEB requests fullscreen inside the browser's input handler itself; carts don't see the difference. *(Confirmed as the fallback from milestone 1, 2026-11-25.)*
- A bus with a low-pass filter, a tweened parameter, and a moving spatial emitter with a listener all work on web, in Firefox and Chrome.
- Sounds load from in-memory bytes, and are decoded inside a load job.
- A sound played late, with the time it should have started, begins at the right offset, or not at all if it would already have finished.
- The frame-stall threshold for dropouts is measured (e.g. a 50 ms hitch every N frames).
- The size increase over milestone 8's baseline is recorded.
- If the Android build is still current, Kira also plays on the device.

**Decision point:** if cpal's main-thread web backend drops out badly, the alternative is an AudioWorklet backend. That needs WASM threads, meaning nightly `-Zbuild-std` plus COOP/COEP headers. That's my decision; don't adopt it silently.
