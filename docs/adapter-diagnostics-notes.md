# Adapter diagnostics: notes for GEEB (November 2026)

These notes summarise the diagnostic cart's output on milestone 1's runtime, from three runs:

- 2026-11-23, on the NVIDIA machine;
- 2026-11-24, on the NVIDIA machine, with the Outdated, Validation and Lost steps added;
- 2026-11-26, on both machines, after the `tick`/`draw` split, as the `carts/diagnostics` crate.

Every surface check passed on every platform, except on Chrome on the AMD machine, which ran on its software fallback adapter (see the third run). The rest of the output is the adapter's info, features and limits, and the device's, which these notes compare.

## Setup

- **NVIDIA machine:** the main dev machine. Arch Linux, KWin on Wayland, NVIDIA GeForce RTX 2070 SUPER, driver 615.78.08. Every run was at 60 Hz.
- **AMD machine:** the test machine, not used for development (2026-11-26 only). Arch Linux, KWin on Wayland, AMD Radeon RX 7800 XT on RADV, Mesa 26.2.7. The window was on a 2560×1440 output at 240 Hz (from `wl_output.mode`); a second output runs 1920×1080 at 144 Hz. The cart ran from `scripts/package.sh`'s archive, a dev build.
- **Native:** Vulkan, the only native backend.
- **Web:** Firefox Nightly and Chrome for Testing, both on WebGPU. Only the second run's browser versions were recorded:
  - Firefox Nightly 163.0a1 (2026-11-23), with no `about:config` changes needed.
  - Chrome 158.0.8127.36.
- **Diagnostic settings:** the committed defaults, `STARTUP` with `PendingSurface::Keep` and no GPU request delay, and `ENDING` set to `Ending::None`. The third run also logs them: `min_dt` 1 ms, `max_dt` 50 ms, a 15 s soak.
- **Request:** `wgpu::Limits::defaults()` (the WebGPU spec defaults) and `wgpu::Features::empty()`, with `apply_limit_buckets: false`.

On the NVIDIA machine, every run's adapter and device output matched the first run's exactly.

## Device limits repeat the request

`Device::limits()` and `Device::features()` return what the device was created with, not what the hardware supports. On every run, on both machines, they matched the request exactly: the WebGPU default limits and no features. Only `Adapter::limits()` and `Adapter::features()` show what's available, so the diagnostic logs both.

Every hardware adapter met the default limits with room to spare, so device creation can't fail on either machine. Chrome's fallback adapter on the AMD machine also met them, some exactly (`max_texture_dimension_2d` was 8192).

## Adapter limits

| Limit | NVIDIA native | NVIDIA Firefox | NVIDIA Chrome | AMD native | AMD Firefox | Requested |
|---|---|---|---|---|---|---|
| `max_texture_dimension_2d` | 32768 | 32767 | 16384 | 16384 | 16384 | 8192 |
| `max_texture_dimension_3d` | 16384 | 16384 | 2048 | 8192 | 8192 | 2048 |
| `max_texture_array_layers` | 2048 | 2048 | 2048 | 8192 | 8192 | 256 |
| `max_bind_groups` | 8 | 8 | 4 | 8 | 8 | 4 |
| `max_sampled_textures_per_shader_stage` | 524288 | 64 | 48 | 1864135 | 64 | 16 |
| `max_storage_buffers_per_shader_stage` | 524288 | 64 | 16 | 1864135 | 64 | 8 |
| `max_storage_textures_per_shader_stage` | 524288 | 64 | 8 | 1864135 | 64 | 4 |
| `max_uniform_buffers_per_shader_stage` | 524288 | 64 | 12 | 1864135 | 64 | 12 |
| `max_uniform_buffer_binding_size` | 65536 | 65536 | 65536 | 2147483647 | 2147483644 | 65536 |
| `max_storage_buffer_binding_size` | 2147483644 | 2147483644 | 2147483644 | 2147483644 | 2147483644 | 134217728 |
| `max_buffer_size` | 4294967295 | 2147483644 | 4294967292 | 2147483647 | 2147483644 | 268435456 |
| `max_vertex_buffers` | 16 | 16 | 8 | 16 | 16 | 8 |
| `max_vertex_attributes` | 32 | 32 | 30 | 32 | 32 | 16 |
| `max_inter_stage_shader_variables` | 31 | 31 | 28 | 31 | 31 | 16 |
| `min_uniform_buffer_offset_alignment` | 64 | 64 | 256 | 32 | 32 | 256 |
| `min_storage_buffer_offset_alignment` | 32 | 32 | 256 | 32 | 32 | 256 |
| `max_color_attachment_bytes_per_sample` | 128 | 128 | 128 | 128 | 128 | 32 |
| `max_compute_workgroup_storage_size` | 49152 | 49152 | 49152 | 65536 | 65536 | 16384 |
| `max_compute_invocations_per_workgroup` | 1024 | 1024 | 1024 | 1024 | 1024 | 256 |
| `max_immediate_size` | 256 | 0 | 0 | 256 | 0 | 0 |

AMD Chrome is left out: it was the fallback adapter, not the GPU.

- **Chrome reports a tier, not the hardware.** It gives 4 bind groups on a GPU with 8, and values like 30 vertex attributes and 28 inter-stage variables. *(Unverified: Dawn may reserve some attributes and inter-stage slots for its own use.)*
- **Firefox mostly passes the hardware values through, with caps.** Per-stage counts are capped at 64 and buffer sizes at 2 GiB, on both machines. It reports the real offset alignments (64 and 32 on NVIDIA, 32 and 32 on AMD). Its 32767 against NVIDIA's 32768 looks like a Firefox cap; the reason isn't known.
- **Only native adapter numbers are hardware facts.** Web numbers are browser policy. If GEEB's defaults are ever raised, Chrome's tier is a realistic ceiling for what still works on the web.
- **AMD is smaller where it matters for textures:** 16384 for 2D textures against NVIDIA's 32768. Both are far above the requested 8192.

## Adapter features

- **Firefox offered the same 13 WebGPU features on both machines,** and so did NVIDIA Chrome:
  - `DEPTH_CLIP_CONTROL`, `DEPTH32FLOAT_STENCIL8`, `INDIRECT_FIRST_INSTANCE`, `CLIP_DISTANCES`, `DUAL_SOURCE_BLENDING`.
  - `TEXTURE_COMPRESSION_BC`, `TEXTURE_COMPRESSION_BC_SLICED_3D`.
  - `TIMESTAMP_QUERY`, `SHADER_F16`.
  - `RG11B10UFLOAT_RENDERABLE`, `BGRA8UNORM_STORAGE`, `FLOAT32_FILTERABLE`, `FLOAT32_BLENDABLE`.
  - `notes/web.md` says optional features vary by browser, OS and GPU, so this is only the list for these two machines.
- **Chrome's fallback adapter offered a different set:** ETC2 and ASTC compression on top of BC, but no `SHADER_F16` and no `DUAL_SOURCE_BLENDING`. A cart can't assume a feature from the browser alone.
- **Native added `IMMEDIATES` and `PRIMITIVE_INDEX`** on the WebGPU side on both machines, plus a long list of wgpu-native features (`SUBGROUP`, `PIPELINE_CACHE`, `MULTI_DRAW_INDIRECT_COUNT`, binding arrays, ray tracing and mesh shaders among them).
- **No `SUBGROUP` on either browser.** Chrome still reports a 32/32 subgroup size on NVIDIA. Either wgpu 30's WebGPU backend doesn't map Chrome's `subgroups` feature, or Chrome doesn't offer it on Linux with NVIDIA; this output can't tell which.
- **BC compression on every hardware adapter, with no ETC2 or ASTC.** That's expected for desktop GPUs.

## Adapter info

| Field | NVIDIA native | AMD native | Firefox (both) | NVIDIA Chrome | AMD Chrome |
|---|---|---|---|---|---|
| `name` | NVIDIA GeForce RTX 2070 SUPER | AMD Radeon RX 7800 XT (RADV NAVI32) | (empty) | (empty) | (empty) |
| `vendor`, `device` | 4318, 7812 | 4098, 29822 | 0, 0 | 0, 0 | 0, 0 |
| `device_type` | `DiscreteGpu` | `DiscreteGpu` | `Other` | `Other` | `Cpu` |
| `driver`, `driver_info` | NVIDIA, 615.78.08 | radv, Mesa 26.2.7-arch1.1 | (empty) | (empty) | (empty) |
| `subgroup_min_size`, `subgroup_max_size` | 32, 32 | 32, 64 | 4, 128 | 32, 32 | 4, 4 |
| `transient_saves_memory` | `Some(false)` | `Some(false)` | `None` | `None` | `None` |

- **The web gives no way to identify the GPU.** `name` is the browser's `description`, which both browsers leave empty, and wgpu always sets `vendor` and `device` to 0 on the web.
- **`device_type: Other` on the web means "not a fallback adapter".** wgpu reports `Cpu` only when the browser sets `isFallbackAdapter`, and AMD Chrome confirmed it: with `--enable-unsafe-webgpu` but not the Vulkan flags in `notes/web.md`, Chrome has no hardware WebGPU on Linux with AMD, and handed out its fallback adapter instead.
- **Firefox's 4 to 128 is the widest subgroup range the spec allows,** in effect "unknown". *(Unverified: it's probably wgpu filling in the spec bounds because Firefox doesn't report the values.)* Chrome passes through NVIDIA's real warp size. RADV's 32 to 64 is RDNA's wave32 and wave64.
- **`transient_saves_memory: Some(false)`** is expected on a desktop GPU, which has no lazily allocated memory. It should be `Some(true)` on Android's tile-based GPUs.

## Frame timing

### How to read the steps

This describes the third run. The first two ran before the `tick`/`draw` split, when the cart ran before the acquire: a diagnostic queued in frame N replaced frame N+1's acquire result, the check read frame N+2, and `will_present` was a prediction rather than whether the frame presented.

Since the split, every run that does anything is one of four kinds:

- **Redraw:** a redraw acquired a texture, then ran `tick` and `draw`.
- **Tick:** the fallback tick ran `tick` only.
- **Draw:** a redraw acquired a texture and only ran `draw`, because the last tick was a fallback tick that hadn't been drawn yet.
- **Draw (coalesced):** a redraw acquired a texture less than `min_dt` after the last tick, and only ran `draw` (milestone 1's D24).

A redraw whose acquire fails runs nothing, and leaves no run behind. Each step's action runs on a redraw (`create`'s on a tick, since only ticks arrive after `destroy`), and its diagnostic reaches the next acquire, so the first run after the action already shows the effect. A step passes if the runs after its action are the expected kinds, in order, where an expected Redraw also accepts a coalesced Draw. Every run that ticks must also have the right `dt`: the time since the last tick, clamped to `max_dt`, within 2.5 ms, and inside `[min_dt, max_dt]`. Runs no step watches (startup, arming, settling) get the same `dt` check, and count as "`dt` misses in unwatched runs".

| Step | Action | Expected runs |
|---|---|---|
| baseline | none | Redraw, Redraw |
| destroy | destroy the surface | Tick |
| create | create the surface, on a tick | Draw, Redraw |
| timeout | simulated `Timeout` | Redraw |
| occluded | simulated `Occluded` | Tick, Draw, Redraw |
| outdated | simulated `Outdated` | Redraw, Redraw |
| validation | simulated `Validation` | Tick, Draw, Redraw |
| lost | simulated `Lost` | Redraw, or Tick, Draw (the slow path) |
| stall | a 70 ms busy-wait, past `max_dt` | Tick, Draw, Redraw |

`lost`'s slow path *(added 2026-11-29, from milestone 2b's XWayland runs)*: recreating the surface blocks the event loop, and on X11 under XWayland it took over 50 ms, past `max_dt`. The fallback tick is then due as soon as recreation returns, and runs before the redraw, which only draws. The surface still recovers, so both sequences pass. The first run decides which one is checked, and the log says when the slow path was taken and how long after the last run the tick came, so a recovery that becomes slow on another platform still shows.

After the script, a 15 s soak checks every run's `dt` while the window is hidden and shown by hand. It logs only Draws, misses, Tick streaks, and hitches (a redraw interval more than twice the typical one), then a summary.

### First run (2026-11-23)

The diagnostic's `dt` values (in milliseconds) were:

| Step | Native | Firefox | Chrome |
|---|---|---|---|
| baseline | 10.3 | 1.0 | 3.3 |
| destroy | 50.0 | 50.0 | 50.0 |
| create | 5.1 | 8.0 | 14.0 |
| timeout | 1.0 | 16.0 | 16.7 |
| occluded | 50.0 | 50.0 | 50.0 |

- **Firefox's values are all whole milliseconds,** which confirms the 1 ms `performance.now()` clamp described in the design brief's "Browsers" section.
- **A tick always reads exactly `max_dt` (50 ms),** because `dt` is clamped to it.
- **The web baseline was a doubled frame that passed.** A presenting frame 1.0 ms (Firefox) or 3.3 ms (Chrome) after the one before means the cart ran twice in quick succession. The checks only bound `dt` from above, so it passed. The most likely cause: on web, winit's `ControlFlow::WaitUntil` is a timer task separate from `requestAnimationFrame`, so when an animation frame came more than 50 ms late (probably the first present building the present pipeline), the fallback tick ran first and the late redraw followed. The first run couldn't show the frame before the check, so the second run logs it.

### Second run (2026-11-24)

Each cell is the checked frame's `dt`, with the previous frame's `dt` in brackets, in milliseconds. Every checked frame matched its expectation, and every previous frame had `will_present: true` except `destroy`'s.

| Step | Expect | Native | Firefox | Chrome |
|---|---|---|---|---|
| baseline | Presenting | 16.0 (2.4) | 14.0 (23.0) | 16.6 (5.6) |
| destroy | Tick | 50.0 (16.8) | 50.0 (17.0) | 50.0 (16.6) |
| create | Presenting | 13.0 (3.5) | 26.0 (1.0) | 20.2 (1.0) |
| timeout | Presenting | 1.0 (16.7) | 17.0 (17.0) | 16.5 (16.8) |
| occluded | Tick | 50.0 (16.6) | 50.0 (17.0) | 50.0 (16.6) |
| outdated | Presenting | 16.8 (16.7) | 17.0 (16.0) | 16.7 (16.6) |
| validation | Tick | 50.0 (16.7) | 50.0 (17.0) | 50.0 (16.7) |
| lost | Presenting | 5.2 (16.7) | 17.0 (16.0) | 16.7 (16.6) |

- **The baseline didn't double this time.** No tick came before the check, so there was no late animation frame, and the first run's explanation is neither confirmed nor ruled out. The short previous frames on native (2.4 ms) and Chrome (5.6 ms) aren't doubled frames: the baseline arms on the first presenting frame, so its previous frame is the second frame of the run, and with Fifo the first acquires return straight away until every swapchain image is queued.
- **`create` reproduced the doubled frame on both browsers.** `create` arms on one of `destroy`'s ticks, with no surface. After that tick, the runtime recreates the surface and requests a redraw, and on both browsers the redraw ran 1.0 ms later: the cart ran on the tick, then again on the redraw. 1.0 ms was the `dt` floor at the time (since replaced by `CartConfig::min_dt`, D24), so the real gap may be shorter. Native's 3.5 ms is the same sequence, but an immediate native redraw is expected there.
  - Why the animation frame came so soon is unknown. *(Unverified: with no animation frame requested during `destroy`, the browser's frame scheduler may be idle and service the first request at its next rendering opportunity rather than the next vsync.)*
  - Either way, it shows the mechanism behind the first run's baseline: on web, a tick and a redraw are separate tasks that can land within a millisecond of each other, and each runs the cart.
- **`destroy`'s previous frame is a redraw with no surface.** Frame N presented and requested a redraw before its requests destroyed the surface. That redraw still runs the cart (with `will_present: false`) and then skips with `NotReady`, requesting nothing, so the tick follows.
- **Simulated surface results return instantly; real ones may not.** Native `timeout` (1.0 ms) and `lost` (5.2 ms) are short because the simulated result costs nothing and the native redraw follows straight away. On web, the redraw waits for the next animation frame, so both read one refresh. A real `Timeout` blocks for wgpu-core 30's `FRAME_TIMEOUT_MS` (1000 ms). For the surface-result steps, `dt` shows GEEB's control flow (redraw or tick), not how long a real acquire takes. Only baseline, `destroy` and `create` reflect real timing.
- **`outdated` presented with a normal `dt` everywhere,** so the reconfigure-and-retry path works.
- **`validation` logged its one expected `surface validation failed` error** on all three and fell back to the tick. A real `Validation` result also reaches the uncaptured-error handler, which is fatal, so this step only covers the skip path.
- **Firefox's values are still whole milliseconds,** and Chrome's presenting frames sit at the 60 Hz refresh (16.6 to 16.8 ms).

### Minimised window on KWin (2026-11-25)

Milestone 1's tier 0: does the fallback tick keep the cart running while a surface exists but no redraws arrive, and does anything block? Two native runs on the NVIDIA machine (driver 615.78.08, KWin 6.8.0, 60 Hz), with the 30 s soak after the script and `WAYLAND_DEBUG=1`. The script passed 9 of 9 both times.

| Window | Hidden by | Times | Redraws | Ticks | Draws | Longest gap | `dt` misses |
|---|---|---|---|---|---|---|---|
| Borderless fullscreen | Alt-Tab to another window (occluded, not minimised) | 3 | 1787 | 4 | 4 | 50.0 ms | 0 |
| Windowed 1280×720 | The title bar's minimise button | 4 | 1113 | 229 | 5 | 50.0 ms | 0 |

- **Windowed, frame callbacks stop and the fallback tick takes over.** Each minimise sent a configure whose single state replaces `activated`, almost certainly `suspended` (`xdg_wm_base` v6 is bound, but `WAYLAND_DEBUG` doesn't print array contents). Ticks then ran every 50 ms: 229 ticks is about 11.5 s, against about 11.7 s minimised. On restore, the first run was a Draw, then Redraws resumed.
- **Nothing blocked.** winit holds `RedrawRequested` until the next frame callback, so GEEB never reaches acquire or present while hidden, and the WSI gets no chance to block. `TickClock`'s design stands.
- **Occluded, nothing stops.** Alt-Tabbing away from the fullscreen window only dropped `activated`. KWin kept sending frame callbacks every 16.7 ms and reporting each frame `presented`, so the cart drew at full rate while covered. KWin seems to send frame callbacks to covered windows and stop them only for minimised ones *(unverified beyond this run)*. Its 4 ticks were single frame callbacks about 50.5 ms late during the switches, each followed by a Draw with no second tick.
- **A redraw in the same wake as the tick deadline draws a stale tick.** At one of the five windowed restores, the frame callback and the deadline landed in the same event-loop wake (the cart measured 50.0 ms since the tick). The redraw is dispatched before `about_to_wait`, so it ran as a Draw of the old tick, and the fallback tick ran 0.4 ms later. The other restores' Draws came 1.8–15.3 ms after a tick. It's the extreme of a wider pattern: any Draw that lands late in the tick interval is followed by a fallback tick within one refresh. So the fallback tick now counts from the last run rather than the last tick (milestone 1's D22).
- **NVIDIA's WSI uses `wp_fifo_v1` and `wp_commit_timer_v1`.** Each present sets a barrier, then waits on it and commits twice. Its commit-timing target is about two refreshes after the last presentation, which is about 33 ms of built-in latency at 60 Hz.

**On the AMD machine** (2026-11-26, the third run's soak, with `WAYLAND_DEBUG=1`), the risk was that Mesa's Wayland WSI blocks in present while the window is hidden. It didn't happen:

- **Minimised, the same as NVIDIA.** One minimise of about 2 s: keyboard focus left and the last frame callback fired at 47.01 s, then nothing but fallback ticks (40 of them, every 50 ms) until the restore at 49.03 s. The first run after it was a Draw, 20.6 ms after the last tick, and Redraws resumed. GEEB never presents while frame callbacks are stopped, so the WSI never gets the chance to block.
- **RADV paces with `wp_fifo_v1` alone.** Each present sets and waits on a barrier, with explicit sync (`wp_linux_drm_syncobj_surface_v1`), and no commit-timing target. The compositor there doesn't advertise `wp_commit_timing_manager_v1`.
- **Occluded, frame callbacks continued but irregularly.** While the window was covered after Alt-Tab (49.87 s to 53.19 s), redraws kept coming, as on NVIDIA, but with intervals of 14 to 46 ms against the usual 4.2 ms. During the switch itself, one 72 ms gap was filled by a fallback tick. NVIDIA's covered window kept a steady 16.7 ms.

### Third run (2026-11-26)

Both machines, native, Firefox and Chrome, with the committed defaults. During each soak the window was minimised and covered by Alt-Tab; in the browsers, the tab was also switched away and back. All of it was done quickly, so the soak still has stretches of normal redraws. The browser versions weren't recorded.

| Platform | Steps passed | Unwatched misses | `create`'s first run |
|---|---|---|---|
| NVIDIA native | 9 of 9 | 0 | Draw, 4.3 ms after the tick |
| NVIDIA Firefox | 9 of 9 | 0 | Draw, 1.0 ms after |
| NVIDIA Chrome | 9 of 9 | 0 | Draw, 2.9 ms after |
| AMD native | 9 of 9 | 0 | Draw, 11.5 ms after |
| AMD Firefox | 9 of 9 | 0 | Draw, 1.0 ms after |
| AMD Chrome (fallback adapter) | 7 of 9 | 0 | Draw, 0.4 ms after |

| Soak | Redraws | Ticks | Draws (coalesced) | Hitches | Typical interval | Longest gap | `dt` misses |
|---|---|---|---|---|---|---|---|
| NVIDIA native | 806 | 32 | 1 (0) | 0 | 16.9 ms | 50.0 ms | 0 |
| NVIDIA Firefox | 799 | 23 | 2 (0) | 2 | 16.9 ms | 500.0 ms | 0 |
| NVIDIA Chrome | 804 | 4 | 2 (0) | 2 | 16.6 ms | 1000.1 ms | 0 |
| AMD native | 3063 | 41 | 4 (2) | 7 | 4.2 ms | 50.1 ms | 0 |
| AMD Firefox | 2353 | 40 | 4 (1) | 6 | 4.2 ms | 1000.0 ms | 0 |
| AMD Chrome (fallback adapter) | 624 | 5 | 10 (6) | 551 | 3.8 ms | 1000.0 ms | 0 |

Each step's runs, in milliseconds. R is a Redraw, with its `dt`. T is a Tick, with its `dt` of 50 and, in brackets, the time since the last tick where that was longer. D is a Draw, with the time since the tick it drew, and Dc is a coalesced Draw. Runs in bold failed their expectation.

| Step | NVIDIA native | NVIDIA Firefox | NVIDIA Chrome | AMD native | AMD Firefox | AMD Chrome (fallback) |
|---|---|---|---|---|---|---|
| baseline | R 16.7, R 17.3 | R 17, R 16 | R 4.7, R 16.8 | R 1.8, R 3.6 | R 4, R 4 | R 4.4, R 47.0 |
| destroy | T | T (51) | T (50.7) | T | T | T (50.7) |
| create | D 4.3, R 16.5 | D 1, R 28 | D 2.9, R 19.6 | D 11.5, R 12.2 | D 1, R 2 | D 0.4, R 1.6 |
| timeout | R 16.6 | R 33 | R 33.4 | R 4.2 | R 9 | R 47.3 |
| occluded | T, D 0.2, Dc 0.9 | T, D 0, R 17 | T (50.8), D 16.2, R 32.8 | T, D 0.1, R 4.1 | T (51), D 0, R 3 | T (50.8), D 0.3, R 26.4 |
| outdated | R 17.9, R 15.6 | R 17, R 16 | R 16.8, R 16.6 | R 8.7, R 3.9 | R 5, R 4 | R 24.4, **T (50.1)** |
| validation | T, D 0.1, R 16.7 | T, D 0, R 16 | T (50.7), D 15.9, R 32.6 | T, D 0.1, R 4.2 | T (51), D 0, R 6 | T (50.1), **T (50.6)**, **D 1.3** |
| lost | R 22.9 | R 33 | R 33.4 | R 15.3 | R 30 | R 46.5 |
| stall | T (70.3), D 13.3, R 29.7 | T (70), D 0, R 14 | T (70.1), D 0.7, R 13.3 | T (70.2), D 4.9, R 9.0 | T (70), D 0, R 5 | T (70.3), D 0.7, R 1.4 |

- **Startup's first draw** was a Draw on native and Firefox, and a Redraw on Chrome, on both machines. Either passes.
- **On web, a failed acquire costs a refresh.** `timeout` and `lost` read about two refreshes on the NVIDIA browsers (33 ms at 60 Hz): the failed redraw runs nothing, and the retry waits for the next animation frame, so the next tick covers both. Native retries straight away (16.6 and 22.9 ms).
- **Firefox draws a fallback tick at once; Chrome waits for the next frame.** After a fallback tick (`occluded`, `validation`), Firefox's Draw came 0 ms later, so it serviced the redraw request straight away. NVIDIA Chrome's came about 16 ms later, at the next vsync, and the Redraw after it then covered two refreshes (about 33 ms).
- **The doubled frame is gone.** `create`'s first run was a Draw on every platform, so the redraw after a fallback tick draws that tick's update instead of ticking again. This was the second run's open question.
- **No `dt` misses anywhere,** in the script, in unwatched runs or in the soaks: over 8,600 soak runs alone, including ticks throttled to a second apart, whose `dt` was clamped to 50 ms.
- **Coalescing happens, rarely.** NVIDIA native's `occluded` step coalesced its last redraw (0.9 ms after the tick), and the 240 Hz soaks coalesced a few. AMD Firefox coalesced one run 0.0 ms after the one before: two runs in the same millisecond of Firefox's 1 ms clock, the case D24 was designed for.
- **Firefox runs at 240 Hz** on the AMD machine, matching native.
- **AMD Chrome measured the fallback adapter, not the GPU.** It ran with `--enable-unsafe-webgpu` but not the Vulkan flags in `notes/web.md`, so Chrome had no hardware WebGPU (see "Adapter info"). It still rendered correctly, which made it look like the GPU was in use. Its redraw interval swung between about 4 ms and 17 to 40 ms, hence 551 hitches. Its two failed steps, `outdated` and `validation`, each had a fallback Tick where the script expected a redraw: no animation frame arrived within 50 ms of the simulated result, so the deadline ticked. That's the designed behaviour, with the right `dt`, so neither is a GEEB fault. A hardware run of Chrome on AMD, with the flags, is still to do.
- **Hidden pages are throttled to about once a second,** as the brief expects. Chrome's longest gap was 1000 ms on both machines; Firefox's was 500 ms on NVIDIA and 1000 ms on AMD. Game time there runs at about a twentieth of real time (50 ms of `dt` per second). Which hand action caused which throttle can't be told from the log alone, but two patterns stand out:
  - Firefox sometimes kept 50 ms ticks through a hidden stretch (22 in a row on NVIDIA, 37 on AMD), so it doesn't always throttle timers straight away.
  - AMD Firefox twice drew Redraws 1000 ms after the previous run: animation frames, not ticks, with no fallback tick between them. Firefox had throttled both `requestAnimationFrame` and timers to about 1 Hz, probably while the window was covered *(unverified)*.

**Earlier the same day, before the default-settings runs** (2026-11-26, NVIDIA machine, logs since deleted):

- **Pending-surface startups, with a 2 s GPU request delay:** `Keep`, `Cycle` and `Destroy` passed on native, Firefox and Chrome, with all 9 steps and 0 `dt` misses each time. With `Destroy`, init ran with no surface, then 4 fallback Ticks, then a Draw once the cart recreated the surface. Android's launch race is covered.
- **`LostTwice`, native:** the cart's report received "surface was lost consecutively without config change", and GEEB exited. Its untouched 15 s soak doubles as a clean native baseline: 902 redraws, no ticks, Draws or hitches, a typical interval of 16.7 ms, and a longest gap of 18.6 ms.

## For GEEB

- **Startup errors:**
  - Software adapters are accepted (the brief's "Fatal errors"). If that changes, reject `DeviceType::Cpu` specifically: rejecting everything that isn't a discrete or integrated GPU would reject every browser.
  - AMD Chrome showed how a software adapter turns up: silently, with working but slow and uneven frames. The diagnostic cart now logs a warning on `DeviceType::Cpu`. A warning from GEEB itself, naming the fix ("enable these Chrome flags"), belongs with the later messages in `milestones/later-decisions.md` (D1), not milestone 1.
  - Nothing can be decided on GPU identity on the web.
- **Eye adaptation:** build the luminance histogram on workgroup atomics. Subgroups aren't on the web, and the default 16 KiB of workgroup storage holds 4096 `u32` bins.
- **Limits:** the WebGPU defaults hold on this machine. Android's adapter limits, at the bring-up milestone, are the next useful data point, because they're hardware values that might fall short of the defaults. vulkan.gpuinfo.org remains the main source for tuning the defaults.
- **Surface size:** the default `max_texture_dimension_2d` of 8192 also limits the surface. *(Unverified for wgpu 30: wgpu-core rejects a larger configuration with `ConfigureSurfaceError::TooLarge`.)* Only a window more than 8192 px wide would reach it.
- **Push constants:** `max_immediate_size` is 0 at the defaults, so a cart that wants immediates needs the configurable limits the brief defers.
- **Frame timing (milestone 3):**
  - Firefox's 1 ms quantisation is the worst case for `dt` smoothing, as the brief expects.
  - A covered window on KWin keeps redrawing on both machines, steadily on NVIDIA and irregularly on AMD (14 to 46 ms at 240 Hz).
  - Hidden browser pages tick about once a second.
- **Doubled frames:** the `tick`/`draw` split removed them, confirmed by the third run on every platform. A fallback tick runs `tick` and sets `undrawn_tick`, and the next redraw that acquires only runs `draw`.
