# Audio: Kira and cpal

**Checked:** 2026-11-20/21. **For:** milestone 10 (audio on web), with on-device checks in milestone 6. **Detail:** `detail/audio.md`.

- **Pinned:** Kira 0.12.6 with no default features, plus `cpal`, `ogg` and `vorbis`. It resolves to cpal 0.18.2 and Symphonia 0.6. Kira 0.12.6 uses glam 0.34.1, and GEEB uses the same glam.
- **Add `cpal-realtime` on Android and Windows only.** Without it, Android gets AAudio's high-latency default buffers. It does nothing on Linux in cpal 0.18.2. Leave `cpal-realtime-dbus` off, since it adds libdbus.
- **Kira's default backend doesn't fit GEEB's lifecycle:** it has no stream pause, it starts the web stream inside `AudioManager::new` (so it can't be resumed after the gesture), it ignores web stream errors, and it `unwrap`s failed restarts on its thread. Decide before milestone 10 whether GEEB writes its own `kira::backend::Backend` over cpal, of about 150–300 lines (the reasons are in milestone 10's plan).
- **Linux:** stay on cpal's default ALSA host (through `pipewire-alsa` on Arch) until a problem is measured. CI needs the alsa-lib headers.
- **Web:** cpal renders each buffer on the main thread, so long frames cause dropouts. Milestone 10 measures the stall threshold.
- **Carts:** Kira's loader rejects files with more than two channels.
