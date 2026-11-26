# Milestone 3: frame timing baseline

**Question:** what do real frame intervals look like on native and web, how much smoothing does `dt` need, and how should the loop treat long blocks?

**Status:** not started.

**Builds on:** 1, 2.

**Dependencies:** none new. Research input: `../notes/winit.md` ("Wayland frame pacing") and `../notes/web.md` ("Timing and activation").

## Done when

- Raw frame intervals under Fifo are logged on native and web (Firefox and Chrome), at 60 Hz and on a high-refresh display if available, including Firefox with `privacy.resistFingerprinting` enabled. These numbers are the input for the smoothing design. Chrome on the AMD machine needs all the flags in `../notes/web.md`: with only `--enable-unsafe-webgpu` it falls back to its software adapter (`device_type: Cpu`) and still renders, as in milestone 1's third run, so check the adapter line first. *(From milestone 1, 2026-11-26.)*
- Acquire (`get_current_texture`) and present are timed separately, alongside the gap between redraws. A redraw acquires before `tick`, so a wait in acquire delays the tick too. With Wayland's fifo-v1, the wait moves from present into acquire.
- Hidden, minimised and occluded windows are covered on both Linux GPUs, with KWin's commit-timing on and off. On KWin with NVIDIA, a window covered by another one (borderless fullscreen, after Alt-Tab) keeps getting frame callbacks at the full refresh rate, so the cart renders at full rate while it can't be seen. On KWin with AMD (RADV, 240 Hz), a covered window also kept getting frame callbacks, but irregularly, at 14 to 46 ms. Find out whether winit sends `Occluded` that GEEB can use to stop requesting redraws. *(From milestone 1, 2026-11-25; AMD added 2026-11-26.)*
- NVIDIA's commit-timing target is about two refreshes after the last presentation. Measure the latency it adds. *(From milestone 1, 2026-11-25.)*
- **The stall policy is settled:** a long block in acquire, present or between redraws counts as a stall, not a frame interval, so it never feeds the smoothing. It covers a native `Timeout`, which re-requests a redraw at once, so a surface that keeps timing out holds the loop in 1 s blocking acquires. *(From milestone 1, 2026-11-24.)*
- Fifo stays the default. *(proposed: a hidden `GEEB_PRESENT_MODE=mailbox` override, for diagnosing NVIDIA-on-Wayland pacing problems; NVIDIA needs driver 580.82.07 or newer there.)*
- Motion driven directly by `dt` is compared with and without a candidate smoothing (EWMA period estimate, snapping, residual), to choose the weight and tolerance, and to confirm game time tracks wall time over a long run. Runs that read less than `min_dt` since the last tick don't tick (milestone 1, D24), so `min_dt` no longer adds game time. Under a coarse clock (Firefox with `privacy.resistFingerprinting`) many runs read 0 and show a repeated frame instead, and the smoothing has to cope with that. *(From milestone 1, 2026-11-24; amended 2026-11-26.)*
- After an artificial 200 ms stall, and after the tab has been hidden for a while, the clamp takes effect.
- Something visibly moves (a scrolling square), so stutter can be judged by eye as well as in numbers.
- *Optional:* a `TimeoutAfter(ms)` diagnostic, for a real-length block on native. Simulated acquire results return instantly, but a real timeout blocks for 1 s (wgpu-core's `FRAME_TIMEOUT_MS`), so the diagnostic cart's `dt` values only reflect real behaviour for its baseline and its destroy and create steps. *(From milestone 1, 2026-11-24.)*
