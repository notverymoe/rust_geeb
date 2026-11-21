# Audio: Kira and cpal (detail)

Read from the cpal 0.18.2 and Kira 0.12.6 sources on 2026-11-20, plus a research pass on 2026-11-21. Where the two disagreed, the source reading wins.

## Versions

- **Kira 0.12.6** (2026-10-27) depends on cpal `0.18.1`, so it resolves to 0.18.2. Kira 0.12.2 moved to cpal 0.18 and Symphonia 0.6. Releases come about one minor a year, with frequent patches, from a single crates.io owner. Whether a 0.13 is planned is unknown.
- **Symphonia 0.6 splits containers from codecs:** `ogg` needs `vorbis`. A missing codec fails at runtime, so a test should decode a real `.ogg` with exactly GEEB's features.
- **cpal 0.19 is coming** (on master): `play` is renamed to `start`, xruns move to `CallbackInfo::xrun()`, the traits require `Send + Sync`, and plain `realtime` works on Linux without D-Bus. Kira needs a release to pick it up.

## Dependencies

- **Kira, always:** `atomic-arena`, `glam` 0.34, `mint`, `rtrb`, `triple_buffer`, `send_wrapper`, and the `pastey` proc macro.
- **cpal by platform:** `alsa`/`alsa-sys` on Linux (links alsa-lib); `ndk`, `ndk-context`, `jni` and `num-derive` on Android (there's no C++ since Oboe was dropped in 0.16); the wasm-bindgen family on web.
- **Wasm size:** unmeasured. Measure against milestone 8's baseline.

## Android

- **Without `realtime`, cpal never requests AAudio's low-latency mode.** If AAudio refuses it, cpal reports `RealtimeDenied` and carries on.
- **cpal sets** the device ID and sample rate, and with `BufferSize::Fixed(n)`, frames per callback `n` and capacity `2n`. It leaves sharing mode at shared and usage at media. On underruns it grows the buffer one burst at a time.
- **Error mapping:** `Disconnected`, `Unavailable`, `NoService` and `InvalidHandle` become `DeviceNotAvailable`. `WouldBlock` and `Timeout` become `DeviceBusy`. cpal never reopens a stream itself.
- **The silent-audio risk:** a known Android bug in shared MMAP streams reports a disconnect as a timeout. cpal maps that to `DeviceBusy`, which Kira ignores. Oboe's rule is to close and reopen on any error.
- **JNI:** `ndk-context` must be initialised before any cpal call, so create the audio manager after `android_main` starts. Check `cargo tree -d` for a duplicate `jni` at bring-up.
- **Not handled by cpal:** audio focus, calls, and backgrounding. Those are GEEB's job; pause the stream on `Suspended`.

## Linux, Windows and web

- **Linux:** cpal 0.18 added native PipeWire and PulseAudio hosts as opt-in features. They're young and need system headers, so stay on ALSA.
- **Windows:** WASAPI shared mode. Default output follows the system default device automatically.
- **Web:** the default host chains `AudioBufferSourceNode`s, rendering each buffer on the main thread in the previous buffer's `ended` event. `play()` calls `AudioContext.resume()`, which stays suspended outside a gesture. The `audioworklet` host needs nightly `-Zbuild-std`, atomics and COOP/COEP, and would need GEEB's own backend.

## Kira's backend

- **Native:** a manager thread checks the stream every 500 ms, and rebuilds on `DeviceNotAvailable`, `StreamInvalidated`, or a change of default device or sample rate. A failed restart `unwrap`s. Errors are kept in a 64-entry ring buffer (`pop_handled_error`).
- **Web:** it builds and plays the stream during `AudioManager::new`, ignores errors, and keeps the stream private.
- **The `Backend` trait** (signatures from 0.10–0.12 docs; check the 0.12.6 source before writing against them):

```rust
pub trait Backend: Sized {
    type Settings;
    type Error;
    fn setup(settings: Self::Settings, internal_buffer_size: usize) -> Result<(Self, u32), Self::Error>; // u32: sample rate
    fn start(&mut self, renderer: Renderer) -> Result<(), Self::Error>;
}
// Renderer: on_start_processing(), process(&mut self, out: &mut [f32], num_channels: u16), on_change_sample_rate(u32)
// AudioManager::backend_mut() -> &mut B
```

- **What a GEEB backend would do:**
  - Build the stream in `setup`, but not play it until `start`, and on web not until the first gesture.
  - Send cpal's error callback into a channel GEEB polls and logs.
  - On Android, close and reopen on any error; on native, rebuild with back-off. Never `unwrap`.
  - Expose `suspend()` and `resume()` for `Suspended` and `onStop`.
  - Kira re-exports cpal as `kira::backend::cpal`, which keeps the versions in step.

## The facade GEEB needs, in Kira terms

| Need | Kira |
|---|---|
| Whole-file sounds | `StaticSoundData`, decoded up front in the load job; clones share memory |
| Music | `StreamingSoundData`, decoded on a background thread. What it does on wasm, with no threads, is unknown |
| From bytes | Through a `Cursor` |
| Playing late | Start position `PlaybackPosition::Seconds(offset)` |
| Buses | Sub-tracks, and send tracks with per-track send levels |
| Underwater | A low-pass `FilterBuilder` on a world bus, with a tweened cutoff |
| Reverb | A reverb effect on a send track |
| Tweens | `Tween { start_time, duration, easing }` on every parameter |
| Rhythm sync | Clocks, with starts at `clock.time() + n` |
| Spatial | A listener and spatial tracks, with attenuation and panning |
| Limits | `Capacities`; exceeding one returns an error rather than allocating on the audio thread |
| Pause everything | Not in 0.12. Use the custom backend's stream pause, or a main-track volume tween |

## Checks

- **Milestone 10:**
  - Can an `AudioContext` created before the gesture be resumed later, in Firefox and Chrome? If not, defer creating the manager and queue commands.
  - Does a firm pad press pass the start gate in Chrome?
  - Dropouts against stall length and buffer size.
  - The wasm size cost, with and without Symphonia.
  - Capacities return an error, not a panic.
  - Vorbis decodes with only `ogg` and `vorbis`.
- **Milestone 6 (on device):** low latency is granted; crackle with and without `cpal-realtime`; recovery after unplugging headphones and connecting Bluetooth; the stream stops in the background.
- **Linux:** recovery after unplugging a USB or Bluetooth device; a 44.1 → 48 kHz change reaches `on_change_sample_rate`.

## Alternatives

- **tinyaudio:** minimal and output-only, but GEEB would write a Kira backend for it.
- **rodio:** already rejected for live adjustment.
- **Direct AAudio:** only worth it for full control of focus, usage and reopening.
