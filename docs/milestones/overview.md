# Milestones

**Set:** 2026-12-02. Each milestone is defined by what [Blackout](../target.md) can do once it's done. Plans stay wide here, and get specific when work starts. Terms are defined in the [index](../index.md#terms).

Milestones build part of GEEB for real and keep the code. GEEB is in alpha, so a finished milestone fixes no API: later ones can rework anything, the `Cart` trait included.

## Files per milestone

- **`bN-name.md`:** the plan: what Blackout can do after it, the scope, and done-when.
- **`bN-decisions.md`:** its decisions, each standing on its own. A changed decision is rewritten in place, not amended by a later one, so there are no chains to follow. At close they fold into `design/`, and the file is deleted.
- **`bN-claude.md`:** Claude's findings, for the current milestone only, with no checklist; the work itself is in the root `todo.md`.

## Done

- **1, runtime skeleton** (2026-11-26): one code path survives async GPU setup, surface loss and every simulated acquire result, on native and both browsers. Background ticks keep the cart running with no surface, minimised, and in hidden tabs.
- **2, presentation** (2026-11-29): both sRGB encode paths are exact (hardware on native, the shader on web). Integer scaling, letterboxing, the bilinear fallback, the surface clamp and fractional scaling (KWin at 132.5%, browser zoom 110–500%) stay pixel-exact.
- **B0, frame timing** (2026-12-03; milestone 3 before the rename): `dt` stays raw, with tick times from the document timeline on web and the acquire's own reading on native, and `max_dt` at 53 ms. Measured on NVIDIA native, XWayland, gamescope, Firefox and Chrome: catch-up bursts follow slow frames only with adaptive sync, on XWayland and in `performance.now()` ([hitch-compensation.md](../notes/hitch-compensation.md)). `PerfMon`'s average frame time matches the timing cart's replay exactly on native and in Firefox. The engine crate is now `geeb-core-wgpu`. WASM (CI's modules): `diagnostics` 2.0 MiB (491 KiB gzipped), `timing` 2.0 MiB (497 KiB).
- **B1, input** (2026-12-13): one fixed controller, a core pad plus a right analog in Tilt, Cursor or Stick, fed by pads through gilrs and keys and the mouse through winit, natively and in both browsers ([input.md](../design/input.md)). The game is focused only while grabbed; Firefox's pointer lock fails through winit #4831, so a pad drives the game there through a refused lock. Turning speeds were set by feel, and menus work on the stick's directions as they are. Debug tooling drives carts unattended: a fixed `dt`, input scripts, raw input, a frame-time log, and frame capture to PNG ([loop.md](../design/loop.md)). Blackout's cart moved to the sprites milestone (B8), so the shadows cart and the tester took its runs. winit is pinned to beta.5, patched to the chorded-button fix. WASM (CI's modules, `--all-features`): `diagnostics` 2.2 MiB (606 KiB gzipped), `timing` 2.2 MiB (611 KiB), `idle` 591 KiB, `tester` 594 KiB, `shadows` 641 KiB; about 60 KiB of each is capture, which only `shadows` turns on ([build.md](../notes/build.md)).
- **B2, VFS** (2026-12-14): `/data/` and `/save/` in one namespace, read and written as futures in the order asked, with exact case natively and atomic writes, and a synchronous NVRAM of at most 64 KiB, natively and in both browsers ([files.md](../design/files.md)). Under Cargo, data comes from the cart's package and saves stay in `target`. Captures are written through the files. Carts poll with `poll_once` until B3's executor. Chrome kept serving moved `/data/` files from its HTTP cache, so `serve.sh` sends `no-cache` ([web.md](../notes/web.md)). WASM (CI's modules, `--all-features`): `diagnostics` 2.4 MiB (636 KiB gzipped), `timing` 2.3 MiB (623 KiB), `idle` 604 KiB, `tester` 607 KiB; the files added about 13 KiB gzipped to each. `shadows` (1.7 MiB gzipped) and `shadows_hybrid` (1.8 MiB) embed about 1 MiB of carpet textures ([build.md](../notes/build.md)).
- **B3, job system** (2026-12-28): carts load in async jobs, on worker threads natively and in what the cart leaves of each frame on web, with results from the tick after the spawn ([files.md](../design/files.md)). A chain of awaits costs no frames, a dropped job stops at its next yield, a hidden tab still loads, and a busy loop hangs with a warning. Firefox can give jobs no idle time, at 180 Hz or beside a faster monitor, so they also get a share of the frame ([web.md](../notes/web.md)). `geeb-textures` loads PNG, WebP, JPEG, JPEG XL, OpenEXR, Radiance and KTX2 into any kind of texture, through the browser's decoder where it can, and Basis files into compressed ones ([textures.md](../design/textures.md)). UASTC loads at 2048² with no late frame at 180 Hz in both browsers. `shadows_hybrid` builds its still volumes in jobs. winit's patch is on upstream's master, which has the chorded-button fix. WASM (CI's modules, `--all-features`): `diagnostics` 2.6 MiB (687 KiB gzipped), `timing` 669 KiB, `idle` 645 KiB, `tester` 650 KiB, `thrasher` 680 KiB and `textures`, with every decoder, 2.1 MiB; jobs and the rest added about 40 KiB to each. `shadows` is 775 KiB and `shadows_hybrid` 825 KiB built alone ([build.md](../notes/build.md)).

## The Blackout milestones

Three phases: B2–B7 build the engine's heavy foundations (files, jobs, saves, HDR output and tonemapping), tried on the existing carts; B8–B9 make a playable 2D prototype with sound, starting Blackout's cart; and B10–B11 build the 3D presentation.

| # | Milestone | Blackout can… |
|---|---|---|
| B2 | VFS | find and read its files, on native and web |
| B3 | Job system | load its level and textures without stalling a frame |
| B4 | Saves | keep its preferences and best runs, and survive being closed |
| B5 | HDR output | present in HDR or SDR, switchable and calibrated by the player |
| B6 | PQ output | present HDR where a driver offers PQ but not scRGB |
| B7 | Tonemapping | map its scene into the display's range, in SDR and HDR |
| B8 | Sprites | run the top-down prototype, minimap included |
| B9 | Audio | be heard: footsteps, noise pings and ambience |
| B10 | Static 3D | be walked in first person under one light |
| B11 | Lighting | show the storm |

- **B2, VFS:** the `/data/` and `/save/` mounts, path rules, exact case natively, atomic asynchronous reads and writes, NVRAM, the sources (files natively; fetch, OPFS and `localStorage` on web), and where each directory is found, under Cargo too ([files.md](../design/files.md)).
- **B3, job system:** load jobs on both executor drivers, over the VFS, with results shown to the cart from the tick after the spawn ([files.md](../design/files.md)). Image decoding (PNG, JPEG, WebP, JPEG XL, OpenEXR and KTX2, each behind a feature) is an add-on, used from jobs. Tried with the load thrasher, and with `shadows_hybrid`'s still-volume builds as jobs ([shadow-volumes.md](../notes/shadow-volumes.md)).
  - **Checks:**
    - web frame times while decoding PNGs from 256² to 2048², in both browsers, give the loading guidance its numbers;
    - a hidden tab still finishes loading;
    - on web, a chain of awaits finishes without waiting a frame for each;
    - a cart busy-looping on a job it just spawned hangs on both platforms, with the debug warning;
    - a job dropped mid-decode stops at its next yield, and its memory comes back;
    - how bad the compiler error is for an `Rc` held across an await.
- **B4, saves:** preferences, checkpoints writing B2's NVRAM, and the lifecycle events on desktop and web (focus loss, `visibilitychange`), and the web error page and panic hook ([files.md](../design/files.md), [loop.md](../design/loop.md)). Tried with the save toy.
  - **Blackout's input preferences:** invert-X, invert-Y and one look sensitivity scaling both the mouse's and the stick's turn, applied over Tilt's settings and saved ([input.md](../design/input.md), "Configuration"). Tried on the shadows cart until Blackout's cart exists.
  - **`PerfMon` empties on hide:** a hidden Firefox tab still redraws about once a second, and its throttled timers hold the fallback tick back, so the average briefly reads about a second before the idle rule catches it.
  - **Decide first:** how a cart cancels a close (open in [loop.md](../design/loop.md)), and walk the Android checkpoint rules against the design, since Android won't test it until after Blackout. Whether the runtime closes the files explicitly at exit: jobs hold `Files` handles to a shared backend, so today the I/O thread finishes queued writes only once the last handle drops, which a job still holding one at exit can delay past the process's end.
  - **Checks:**
    - saves survive `kill -9` mid-write in a loop;
    - NVRAM over its cap fails cleanly, natively and on web, and a full `localStorage` reaches the cart as an error;
    - after a fatal error, the cart's GPU work in `Checkpoint` and `Exiting` raises no second report;
    - a fatal error, and a deliberate panic, show in the page in both browsers.
- **B5, HDR output:** the unsafe crate and the wgpu-hal device path, the scRGB present, the HDR/SDR toggle and the player's calibration (paper white and headroom), saved as preferences through B4, plus device loss's essentials (one fatal report, on the final device-creation path). Linux on Wayland, on both GPUs; web stays SDR. Tried on the shadows cart, whose lightning gives the bright spikes. Its design is in [rendering.md](../design/rendering.md), its facts in [hdr.md](../notes/hdr.md) and [device-loss.md](../notes/device-loss.md).
  - **Decide first:** re-read hdr.md's and device-loss.md's facts against wgpu 31, since both were checked against 30.0.2.
  - **Checks:**
    - a framebuffer 1.0 patch beside the desktop's white at the default calibration, on each GPU;
    - `WAYLAND_DEBUG=client` shows each driver forwarding the metadata;
    - one report from each way of losing the device;
    - a KWin fractional-scaling spot check on the AMD machine.
- **B6, PQ output:** a 10-bit PQ surface with BT.2020 primaries, chosen when scRGB isn't offered. The present converts BT.709 to BT.2020, clamps, then PQ-encodes. It's what HDR on Android, gamescope and some Windows drivers is likely to need ([hdr.md](../notes/hdr.md)).
  - **A forced-PQ override** for testing, since both dev GPUs prefer scRGB. Never chosen on NVIDIA: PQ without metadata gets the client disconnected.
  - **Checks:** a framebuffer 1.0 patch matches the desktop's white, and a saturated patch beside it isn't oversaturated, which a missing matrix would cause.
- **B7, tonemapping:** a tonemap pass, as an add-on, targeting the headroom B5 provides, with one function for SDR and HDR. Ship one simple curve first, as authored below its knee (BT.2390 on maxRGB, or the knee with crosstalk), tried on the shadows cart's scene, and compare the others later on Blackout's lit scene ([tonemapping.md](../notes/tonemapping.md)). Direct mode comes with it, for carts that write the surface themselves, and with it whether `draw` takes its target as an argument ([rendering.md](../design/rendering.md)).
- **B8, sprites:** pixel-perfect sprite utilities, as an add-on. Blackout's cart is created here, reading input through the cart-facing API, as the seed of the top-down prototype.
  - One draw per sprite, with culling (a scissor rect for the minimap). Sprite data sits in one storage buffer indexed by `instance_index`, so batching later only merges draws.
  - Positions in whole framebuffer pixels, source rects in texels, nearest sampling.
  - Depth testing against a target the cart owns, with a helper to create one. Depth can vary across a quad, so sloped walls, characters and grass cut into each other.
  - Translucent sprites still need back-to-front submission, so carts can order their own calls.
  - Textures load through B3's jobs, and upload with `TextureUpload` ([textures.md](../design/textures.md), "Upload"). Generating their mips on the GPU comes here.
- **B9, audio:** GEEB's audio API over Kira: pitch-varied sounds, streamed music and ambience, buses, a listener and emitters, and web's gesture gate. Audio pauses and resumes with B4's lifecycle events. Decide whether GEEB writes its own Kira backend ([kira.md](../apis/kira.md)).
- **B10, static 3D:** glTF meshes for the kit, mesh upload, mipmapped textures, and first-person walking. One directional light, through B7's tonemap.
- **B11, lighting:** the cart adds point lights, fog, lights-out and lightning, through B7's tonemap.

## Add-ons, when Blackout needs them

- **Bitmap fonts:** before the end screen.
- **Animation:** glTF skins and clips, sampled on the CPU into a joint palette that's uploaded each frame, with skinning in the vertex shader.

## After Blackout

- **Windows,** once there's a test PC: Blackout, and Windows HDR.
- **Android:** bring-up, the lifecycle on a device, the pad backend and the grab reported held (both required to play), and audio on the device. Compliant Vulkan drivers only, Snapdragon first. It also needs a log-level source (no environment or URL there), and CI checks the Android target from bring-up on ([android.md](../notes/android.md)).
- **B12, resolution options:** Blackout can be played at 320×180, 320×240, 320×200 shown at 4:3 (non-square pixels) or native fullscreen, as well as 640×360, chosen by the player. 3D hides non-integer scaling better than pixel art, so the 4:3 sizes live here and not in the shmup.
  - **Decide first:** where the size lives.
    - In GEEB's framebuffer: the scene samples straight onto the screen, but the pixel-space UI (minimap, meters, items held) has to fit 320×200, and the framebuffer is replaced on each change.
    - In Blackout's scene target: GEEB stays fixed at 640×360 and the UI keeps one layout, but the scene is scaled twice, by 1.5× (or 1.5× by 1.8× for 320×200) into the framebuffer before the integer scale. Nothing in GEEB changes.
  - **Sharp bilinear** for the non-integer scales: 320×240 is ×4.5 at 1080p, and 320×200's rows are always 1.2× taller than its columns.
  - **Native fullscreen:** B8's sprites are placed in whole framebuffer pixels, so the minimap and meters need a scale, or come out tiny at 2160p.
  - **Checks:**
    - each size at 1080p and 1440p, by eye, for shimmer while turning, and the UI readable at 320×200;
    - switching size mid-game, on native and in both browsers, with browser zoom at 110% and 150%;
    - if the framebuffer takes the sizes, one `FramebufferReconfigured` per switch, before that run's `tick`.

## The shmup

A second demo cart, after Blackout: a horizontal shmup at game-jam scope, entirely 2D and SDR on the default 640×360 framebuffer, integer-scaled and letterboxed. Each S milestone is defined by what the shmup can do once it's done, and gives a "Later" item the workload it was waiting for. Collision stays as circle tests, with swept tests only if fast bullets tunnel; no physics add-on.

| # | Milestone | The shmup can… |
|---|---|---|
| S1 | One stage | be played solo through one stage, on Linux and web |
| S2 | Bullets | fill the screen with bullets at a steady frame rate |
| S3 | Pacing | scroll without visible judder |
| S4 | Co-op | be played by two, with pads joining and leaving |

- **S1, one stage:** built on what Blackout shipped (input, sprites, the VFS, jobs, saves for high scores, audio), with no new engine work. It's the baseline S2 and S3 measure against.
  - **Checks:**
    - the web build's size without the 3D, HDR or animation add-ons, against Blackout's, which shows whether the add-on split keeps WASM small;
    - windows of any shape (resized, browser tabs, 16:10, ultrawide) stay integer-scaled and letterboxed.
- **S2, bullets:** sprite batching, merging B8's one draw per sprite into instanced draws over the storage buffer it already uses.
  - **Decide first:** the bullet count to hold, from S1's patterns.
  - **Checks:** frame times at that count, before and after batching, on both GPUs and in both browsers.
- **S3, pacing:** frame-time lows first, then hitch compensation and `dt` snapping only if the scroll stutters ([hitch-compensation.md](../notes/hitch-compensation.md)).
  - **Decide first:** how the scroll speed is set. Positions are whole framebuffer pixels, so a speed that doesn't divide into the refresh rate judders even with perfect pacing; that has to be told apart from pacing faults before any fix is judged.
  - **Checks:**
    - the scroll by eye at 60 Hz and each display's highest rate, fixed and with adaptive sync, on native and in both browsers;
    - frame-time lows with and without each fix, on a stage replayed from recorded input.
- **S4, co-op:** two players, one device each, building device-to-player assignment and hotplug claims first ([local-multiplayer.md](../features/local-multiplayer.md)), unless they've been built by then.
  - **Decide first:** what the stage does while a player's pad is gone. GEEB keeps the player's claim and reports the pad status; the game's response is the cart's.
  - **Checks:** pads plugged and unplugged mid-stage, a pad beside the keyboard, and two pads of the same model, on native and in both browsers.

## Watched, not planned

- **WASM size:** CI's `wasm` job reports each cart's size; note it at each milestone's close ([build.md](../notes/build.md)).

## Later

- **Timing:** present timing on native; render-ahead; `Timeout` backoff; a mailbox override; timing runs on the AMD machine (60 Hz fixed, 240 Hz fixed and with adaptive sync: is NVIDIA's behaviour driver-specific, and where does Mesa's wait land?), gamescope and Windows.
- **Rendering:** MSAA helpers; a frame rate lock; Firefox canvas `viewFormats`; eye adaptation.
- **Input:** rumble, through gilrs's force feedback natively and `vibrationActuator` on web ([gilrs.md](../apis/gilrs.md)). Firefox's grab and Tilt, checked with the tester once winit fixes issue #4831; the winit patch goes once a release has the chorded-button fix ([winit.md](../apis/winit.md)).
- **Content:** MikkTSpace tangents; parry as an add-on.
- **Jobs:** batch jobs, splitting one job's work across cores through rayon natively (deferred from B3; research in [async-task.md](../apis/async-task.md)). Heavy tasks in a web worker, texture loads first, so that nothing stalls the page (measured and designed in [web.md](../notes/web.md), "Tasks in a worker, later"), and with it a limit on how many run at once natively.
- **Errors:** WebGPU error messages that name the fix; whether every uncaptured error stays fatal in release builds.
- **Distribution:** licence notices before the first public release ([distribution.md](../notes/distribution.md)).
- **Tools in games:** a launch flag (native) or URL parameter (web) runs one of GEEB's tool carts, starting with key rebinding, against the game's `/save/`. It needs the entry point to move above `geeb`.
- **Tooling:** a `cargo-deny` ban on duplicate `glam` versions; `cargo-vet` after Blackout.
