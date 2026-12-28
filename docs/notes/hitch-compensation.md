# Hitch compensation (deferred)

**Checked:** 2026-12-03. **For:** the shmup's S3, only if its scroll shows catch-up bursts. Every measurement so far is an artificial stall on an idle GPU. The replay input is the timing cart's logs, written to `target/timing/`; the ones behind these measurements weren't kept, so record new ones when this is next profiled.

## The problem

- **Under Fifo, a slow frame lets the swapchain drain.** The next frames then render back to back through the free images, while the display still shows them a refresh apart. Raw `dt` makes motion jump, then crawl.
- **Seen after every slow frame** on native Wayland with adaptive sync and on XWayland. Expected on Windows, where the acquire blocks.
- **Not on web:** the document timeline removes the bursts.

## The design, if it's built

Start with lateness, the floor, `depth` and the pacing gate. Add the rest only if traces show it earns its place.

- **Input:** the raw intervals of redraw ticks, from post-acquire timestamps.
- **Average:** an EWMA (α ≈ 0.1), excluding slow intervals (over 1.5× the average) and floored ticks.
- **Lateness:** a one-sided CUSUM, `late = max(0, late + raw − average − drain)`, with the drain at 5% of the average. It catches slowdowns spread over several frames.
  - A tick that waited on the display resets it.
  - Every comparison in a tick uses the state from before the tick, so a tick's floor is decided before its own wait can reset lateness.
- **Pacing gate:** the floor arms only while the loop has been waiting (an EWMA of acquire-to-previous-present above half the interval). A loop that never waits has no queue to drain. That covers CPU-bound carts and VRR inside its range, with no need to detect VRR.
- **Floor:** armed once lateness passes half the average. While armed, a tick below 0.9× the average from before arming gets that as its `dt`.
- **Disarm:** when lateness returns to 0, on an on-pace tick, or after `depth` floored ticks. `depth` should be a cap of 2–3, not the frame latency setting (XWayland queued two frames at latency 1).
- **Debt:** the time the floor adds is repaid at up to 5% per tick, never below the floor. Debt above `depth` × the average is forgiven.
- **Resets:** three slow intervals in a row, startup, a fallback tick, a surface configure. `dt` stays raw for the first 8 steady intervals.
- **Order:** the `min_dt` gate decides on raw time; the filter runs before the `max_dt` clamp.

## Measured

The timing cart's runs, 2026-11-30, NVIDIA RTX 2070 SUPER, driver 615.78.08. The AMD runs are in "Later".

- **Native Wayland (KWin), fixed rate (60 or 180 Hz): no bursts.** Frame callbacks pace the loop and nothing queues in the swapchain, so a slow frame rounds up to whole refreshes and the next is steady.
- **Native Wayland with adaptive sync at 180 Hz: exactly one burst frame** (0.8–2.5 ms) after every slow frame. Its display time is inferred, not measured; present timing would confirm it.
- **XWayland: bursts after slow frames,** as expected on Windows, because the acquire blocks for the rest of the refresh. At frame latency 1, a 2.5× frame is still followed by two short frames, so more is queued than the latency asks for.
- **gamescope (nested):** bursts about 0.25 ms apart, then one block in acquire for the rest of the cycle: about 720 presents a second for 90 shown. Game time stays exact; the cost is power.
- **Web:** `performance.now()` shows bursts after slow frames and after the browser's own stalls (26–42 ms, then a short frame); the document timeline shows neither, and both add up to the same time.
- **The gate at 5% was too low:** at 180 Hz, the 0.5 ms compositor turnaround is above it. Waits run at least 88% of the interval on steady runs, at most 11% on the run that decides whether to arm, and 18–47% on burst frames where acquire blocks. Half the interval sits in the gap.
- **The wait reset has to stay:** without it, lateness lingered about 38 frames after a missed refresh at a fixed rate, and a spontaneous late callback looked like a burst.
- **The EWMA catching up:** three 1.4× frames lifted the average 14%. Proposed: don't feed the average while lateness is above zero.
- **gamescope:** the loop isn't paced and every tick waits, so nothing arms. That's correct.

## Rejected

- **Clamping `dt` to ±15% of an average:** at 40 fps on a 60 Hz display, frames alternate one and two refreshes, and the band would distort that real cadence. After a hitch, the average lags, so the lower bound speeds the game up; and any real rate change becomes a temporary speed change.
- **A floor that's always on, limited only by a debt budget:** whenever the frame rate rises (a heavy scene ending, 30 → 60 fps), every faster frame gets floored and borrows time, giving several frames at about 1.8× speed, then about a second at 0.9× while the debt is repaid.
- **A median of recent intervals as the estimate:** on an irregular mix of one- and two-refresh frames, the median is often the two-refresh value when a one-refresh frame arrives, so that frame is floored, the long ones are trimmed to repay, and the error persists for as long as the mix lasts.
- **Seeding the estimate from the monitor's nominal refresh rate:** GEEB never assumes a refresh rate, and the web has none to read.
- **Stopping the floor once debt reaches its cap:** in a run of hitches, the uncorrected bursts come back, and steady pacing matters more than the cap.
- **Counting time the `max_dt` clamp discards as repaid debt:** it breaks the invariant that game time plus clamp discards equals wall time, to save a 5% slowdown nobody would notice after a stall that long.
- **Godot's FPS-drift gate** (turning smoothing off when the long-run and short-run rates disagree): it guesses from statistics what the pacing gate measures directly. A CPU-bound cart at a steady rate inside the VRR range looks stable, so the gate would leave the floor on with no queue to drain.
- **A separate, lower floor ratio for VRR:** it needs to know whether VRR is on, which GEEB can't tell.
- **Lateness that decays in proportion to itself** (`late × (1 − β)`): it eats into a big hitch's real lateness as much as it removes estimator bias. A constant drain only removes what's below it, and the wait reset removes bias where it arises.

## Related

- **Present timing** (`VK_EXT_present_timing` with `VK_KHR_present_id2`; Mesa 26.1+, NVIDIA 595+, Android 17) gives real display times and the refresh duration. That's the proper fix on native.
  - wgpu doesn't expose it.
  - The swapchain needs a creation flag, and present IDs go in `vkQueuePresentKHR`'s chain, both built by wgpu-core, so upstreaming is likely required. Raise it early.
  - Wayland's `wp_presentation` feedback might work sooner, through an unsafe crate on winit's connection, with the same risk that ruled out reading the compositor's colour description: a protocol error kills winit's connection too.
- **Render-ahead:** GEEB queues N virtual framebuffers and presents the oldest each redraw. A long frame then doesn't miss a refresh, at a refresh of latency per queued frame. It needs predicted display times, so it waits on present timing.
- **`dt` snapping:** estimate the period from a window of timestamps divided by the refresh count, snap to multiples, and drop the lock if the residual passes half a period. Only if a cart shows visible stutter from raw `dt`.
- **Idle tick cadence:** fallback ticks at the last warmed average (capped at 60 Hz) rather than every `max_dt`.
