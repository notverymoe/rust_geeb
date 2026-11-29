# Milestone 3: remaining work

Everything left in milestone 3, by part: **3a** (measuring the loop) is current, and **3c** (frame statistics) follows it and closes the milestone; 3b was retired on 2026-12-01. Each part has its decisions, runtime work, runs, Claude's work and closing, in the order they have to happen. Updated 2026-12-01. The code wins wherever this disagrees with it. The detail lives in [`docs/milestones/`](docs/milestones/): the plans ([03a-measuring.md](docs/milestones/03a-measuring.md), [03c-frame-statistics.md](docs/milestones/03c-frame-statistics.md)), the decisions ([03-decisions.md](docs/milestones/03-decisions.md), which keeps the next number), and Claude's findings ([03-claude.md](docs/milestones/03-claude.md): "First runs" and "After D10"). Hitch compensation's design, its planned work and its findings are in [hitch-compensation.md](docs/notes/detail/hitch-compensation.md).

Who does what: **hers** is runtime code and running things; **Claude's** is tests, docs, the timing cart, and reading the logs.

## Done so far

- **`PresentSettings::maximum_frame_latency`** (D8), clamped to 1 or 2 in the surface configuration, with its tests. The default stays 2 (2026-11-30). `WgpuCtx::maximum_frame_latency` exposes it, for hitch compensation's `depth` if that's built.
- **`FrameTiming`** (D7): `FrameTiming { current, previous }` of `FrameCheckpoints` in `runtime/frame_timing.rs`, with docs and tests (tests not run yet). Without `diagnostics` it expects `unreachable_pub`, and `dead_code` outside tests.
- **The timing cart** (D9), run on NVIDIA native at 60 Hz fixed, 180 Hz fixed and 180 Hz with adaptive sync, at both frame latencies; on XWayland at 60 Hz fixed (latency 2) and at 180 Hz (latency 1) with adaptive sync off, automatic and forced on; in Firefox and Chrome at 60 and 180 Hz, Firefox also cross-origin isolated (`ISOLATE=1` in `serve.sh`); and nested in gamescope. It now uses GEEB's defaults: frame latency 2 and `max_dt` 53 ms.
- **The web tick's timestamp** (D10): `Timestamp`, with redraws on the document timeline on web, one origin for both web clocks, the lag correction for Firefox, and `TickClock`'s clamp (its test not run yet). Checked in Chrome and Firefox.
- **`max_dt` defaults to 53 ms** (D11), off whole numbers of refreshes.
- **Decided:** gamescope is a target, checked every so often for frame pacing only (in [CLAUDE.md](CLAUDE.md)); the first frame's pipeline build moves to milestone 4 ([04-hdr-output.md](docs/milestones/04-hdr-output.md)).
- **Removed:** the exclusive fullscreen hack from the XWayland runs.
- **3b retired** (2026-12-01): hitch compensation is [later-decisions.md](docs/milestones/later-decisions.md) D21, with its design, the retired plan and the findings in [hitch-compensation.md](docs/notes/detail/hitch-compensation.md). Frame-time reporting moved into milestone 3 as frame statistics, split out of 3a as 3c the same day; D17 keeps only the snapping revisit.
- **Occluded dropped** (2026-12-01): GEEB doesn't stop redraws on winit's `Occluded` (winit doesn't send it on Wayland, Windows or Android, and KWin keeps frame callbacks going to covered windows).
- **Docs:** one to-do list (this file); `03-claude.md` holds Claude's findings only. D6's gate starts at half the interval, the 3a and 3b plans are brought up to date, and the brief and `CLAUDE.md` take D16's tonemapping wording (2026-12-01).
- **Lints:** `SimulatedQueue` has a `const fn new()` on both versions; `doc-valid-idents` in `clippy.toml` accepts KWin, XWayland, SteamOS and scRGB.

## 3a: measuring the loop (current)

### Decisions (hers)

1. [ ] **Real `Timeout`s and their backoff** ("Long blocks" in [03a-measuring.md](docs/milestones/03a-measuring.md)): none in any run so far. Agreed (2026-11-30): decide after the hidden-window runs (Runs, item 2). If they're clean too, the backoff moves to [later-decisions.md](docs/milestones/later-decisions.md); if not, building one becomes runtime work here.

### Runtime work (hers)

1. [ ] **One clamp for the frame latency:** `clamp(1, 2)` is written in both `WgpuCtx::maximum_frame_latency` and `create_surface_configuration`; one `pub(crate)` function both call keeps them from drifting.
2. [ ] **A hidden `GEEB_PRESENT_MODE=mailbox` override,** for diagnosing NVIDIA-on-Wayland pacing.

### Runs (hers; Claude reads the logs)

Release builds (`cargo run -p timing --release`, `scripts/web/serve.sh timing release`).

1. [ ] **`cargo test -p timing` and `cargo test -p geeb`:** the analysis changes, `FrameTiming`'s tests and `TickClock`'s clamp test haven't been run yet.
2. [ ] **Hidden, minimised and occluded windows** on both GPUs, with KWin's commit-timing on and off: what the fallback ticks and frame callbacks do, and whether any `Timeout`s appear (decision 1).
3. [ ] **The AMD machine,** native: 60 Hz fixed, 240 Hz fixed and 240 Hz with adaptive sync, at frame latency 2. Is any of NVIDIA's behaviour driver-specific? Also where the wait lands: in the event loop before `RedrawRequested` (winit's frame callback, as on NVIDIA), or in the acquire or present (Mesa's WSI, on its own frame callback or a `wp_fifo_v1` queue).
4. [ ] **Chrome and Firefox on the AMD machine.** Chrome needs all the flags in [web.md](docs/notes/web.md); check the adapter line isn't `Cpu` first.
5. [ ] **One `WAYLAND_DEBUG=1` capture** on NVIDIA: a check that `pre_present_notify` precedes every present. Also whether the WSI binds `wp_fifo_manager_v1` and `wp_commit_timing_manager_v1`, on the AMD machine as well.
6. [ ] **`vulkaninfo` on both machines** for `VK_EXT_present_timing` and `VK_KHR_present_id2` (input to D18 in [later-decisions.md](docs/milestones/later-decisions.md)).
7. [ ] **Real `Timeout`s:** whether any appear across all of the above, and if they do, whether events and the fallback tick run between the 1 s blocking acquires.
8. [ ] **By eye:** watch the square at 60 Hz and on the high-refresh display, native and both browsers, with raw `dt`, and say what's seen, especially around the orange (disrupted) frames.
9. [ ] *When a machine is available, not blocking:* **Windows.** The acquire blocks there, so frames queue as on XWayland: where frame latency matters and bursts are longest.
10. [ ] *Optional:* isolated Firefox with D10's lag correction. Its lag measured the same as unisolated, so it should pass as that did.
11. [ ] *Occasional, not blocking:* **gamescope** (XWayland inside it unless noted): first on the AMD machine, which is what SteamOS runs on, to see whether its acquire blocks once per refresh or renders bursts as NVIDIA's did; then on NVIDIA without `--adaptive-sync`, and on the 60 Hz display, to explain the halved cycle; and one run with `--expose-wayland`.

### Claude's work

1. [ ] **Reading each run** above, and recording it in [03-claude.md](docs/milestones/03-claude.md).
2. [ ] **Fixing what the first test runs turn up** (Runs, item 1) in the tests Claude wrote: the timing cart's analysis (lateness with the wait reset, the drift), `FrameTiming`'s tests and `TickClock`'s clamp test. Also whether the `unused_self` expectation on native `FrameClock::read` is met.
3. [ ] **Docs for the mailbox override** (runtime item 2), once it's in.

### Closing 3a

1. [ ] Its own entry in the brief's "Measured results" ([design-brief.md](docs/design-brief.md)), with the logs kept as hitch compensation's replay input; its decisions (D7 to D11) recorded and removed from [03-decisions.md](docs/milestones/03-decisions.md); the brief's target platforms gain gamescope; [index.md](docs/index.md) moves the current milestone to 3c.

## 3c: frame statistics (after 3a)

### Runtime work (hers)

1. [ ] **Frame statistics** ([03c-frame-statistics.md](docs/milestones/03c-frame-statistics.md)): engine code, not behind `diagnostics`. Count app-side frame times, acquire to acquire, from the same stamps as `dt` (the timeline on web); every run that presents is a frame, draw-only runs included, and fallback ticks aren't; an interval is skipped only when its fallback tick came at least half of `max_dt` after the previous present returned (the loop sat idle), so a hitch's long interval still counts (no pausing). Report fps and mean frame time over about the last second (elapsed time over frame count), the 1% and 0.1% lows as the 99th and 99.9th percentiles plus the worst frame, each `None` until its window holds at least 1/q frames. Store them in log-bucketed histograms (64 sub-buckets per power of two of microseconds), written in-house: a rolling window of two histograms swapped every 60 s, and a session histogram the cart can reset.

### Claude's work

1. [ ] **Frame statistics tests and docs,** once runtime item 1 is in: unit tests in a `tests.rs` (bucket indexing at power-of-two edges and its error bound, percentiles against a sorted reference, `None` below the minimum count, the window swap, an idle fallback tick skipping its interval while a hitch's fallback tick doesn't, draw-only runs counting, a session reset), and the docs.
2. [ ] **The timing cart logs the statistics** beside its intervals, then a check that they agree to within the bucket error.

### Closing 3c, and milestone 3

1. [ ] 3c's entry in the brief's "Measured results"; D4 goes into the brief, replacing the "`dt` smoothing" paragraph and its "Later" entry; D5's mentions leave the brief ("Ticks and frames" and "Browsers"); [index.md](docs/index.md) marks milestone 3 done.
