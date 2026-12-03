# Audio: Kira and cpal

**Checked:** 2026-11-20/21, from the Kira 0.12.6 and cpal 0.18.2 sources. **For:** B6.

## Versions

- **Kira 0.12.6,** no default features, plus `cpal`, `ogg` and `vorbis`. It resolves cpal 0.18.2 and Symphonia 0.6, and uses glam 0.34.1, GEEB's glam. It has a single owner and about one minor release a year.
- **Symphonia 0.6:** `ogg` needs `vorbis`, and a missing codec only fails at runtime. A test should decode a real `.ogg` with exactly GEEB's features.
  - **MPL-2.0,** which is why `deny.toml` allows it. Its copyleft is per file: changes to Symphonia's own files stay MPL and their source has to be offered, while code that only uses it can be under any licence. It needs a notice in the licence notices before the first public release. Until Kira is used, cargo-deny reports the allowance as unused.
- **cpal 0.19** is coming (`play` becomes `start`, `Send + Sync` traits, `realtime` without D-Bus), and needs a Kira release.
- **Always pulled in by Kira:** `atomic-arena`, `glam`, `mint`, `rtrb`, `triple_buffer`, `send_wrapper`, and the `pastey` proc macro. The wasm size is unmeasured.

## Platforms

- **Linux:** cpal's default ALSA host, through `pipewire-alsa`. CI needs the alsa-lib headers. cpal's PipeWire and Pulse hosts are young and need headers.
- **Windows:** WASAPI shared mode, which follows the default device.
- **Web:**
  - cpal chains `AudioBufferSourceNode`s, rendering each buffer on the main thread, so long frames cause dropouts.
  - `play()` calls `AudioContext.resume()`, which needs a gesture.
  - The `audioworklet` host needs nightly `-Zbuild-std`, atomics and COOP/COEP.
- **Android:**
  - Enable `cpal-realtime` (Android and Windows only, never `-dbus`), or AAudio gets high-latency buffers.
  - `ndk-context` must be initialised before any cpal call.
  - cpal never reopens a stream. A shared MMAP disconnect reported as a timeout becomes `DeviceBusy`, which Kira ignores, so reopen on any error.
  - Audio focus and backgrounding are GEEB's job: pause on `Suspended`.

## Kira's backend doesn't fit GEEB's lifecycle

- **The default backend:**
  - It has no stream pause.
  - It starts the web stream inside `AudioManager::new`, so it can't wait for the gesture.
  - It ignores web stream errors.
  - It `unwrap`s a failed restart on its thread (the native manager checks every 500 ms).
- **A GEEB backend** (`kira::backend::Backend`, about 150–300 lines; check the 0.12.6 source for the signatures):
  - build in `setup`, play in `start` (on web, after the gesture);
  - send errors to a channel GEEB polls;
  - reopen on any error on Android, and rebuild with back-off on native;
  - expose `suspend()` and `resume()`.
- **Kira re-exports cpal** as `kira::backend::cpal`, which keeps the versions in step.

## The facade, in Kira terms

| Need | Kira |
|---|---|
| Sound effects | `StaticSoundData`, decoded in a load job; clones share memory |
| Pitch variance | playback rate on each play |
| Music, ambience | `StreamingSoundData` (decodes on a thread; wasm behaviour unknown) |
| Buses | sub-tracks; send tracks with send levels |
| Low-pass, reverb | `FilterBuilder` with a tweened cutoff; a reverb on a send track |
| Tweens | `Tween { start_time, duration, easing }` on every parameter |
| Spatial | a listener and spatial tracks |
| Limits | `Capacities`, which errors rather than allocating on the audio thread |
| Pause everything | not in 0.12: the custom backend, or a main-track tween |

Kira's loader rejects more than two channels.

## Checks

- **Web:** can an `AudioContext` made before the gesture be resumed later? Dropouts against stall length; the size with and without Symphonia; `Capacities` erroring rather than panicking.
- **Linux:** recovery after unplugging a USB or Bluetooth device; a 44.1 → 48 kHz change.
- **Android:** low latency granted; crackle with and without `cpal-realtime`; headphones and Bluetooth; the stream stops in the background.
