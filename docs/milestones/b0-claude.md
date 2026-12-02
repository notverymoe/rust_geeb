# B0: findings

Claude's findings from the timing cart's runs (2026-11-30), NVIDIA RTX 2070 SUPER, driver 615.78.08. Logs are in `target/timing/`. The code overrules these notes.

## Native Wayland (KWin)

- **Frame callbacks pace the loop, not the acquire.** Acquire takes about 50 µs and present about 120 µs (debug; 17 and 60 µs in release). The rest of the interval passes in the event loop, waiting for the callback `pre_present_notify` asks for. Nothing queues in the swapchain.
- **At a fixed rate (60 or 180 Hz), no bursts:** slow frames round up to whole refreshes, and the next is steady.
- **With adaptive sync at 180 Hz, every slow frame is followed by exactly one burst frame** (0.8–2.5 ms). Its display time is inferred, not measured; present timing would confirm it.
- **The loop's wait** is 88–98% of the interval on steady runs, and at most 11% on the run after a slow frame with adaptive sync. A loop that isn't waiting still waits about 0.55–0.66 ms: the compositor turning the callback round, in debug and release alike.
- **Frame latency 1 against 2:** no difference that matters.
- **The first frame** spends about 5.6 ms (release) building the present pipeline.

## XWayland

- **The acquire blocks instead,** for the rest of the refresh. Bursts follow slow frames, as expected on Windows.
- **At latency 1, a 2.5× frame is still followed by two short frames,** so XWayland or the driver queues more than the latency asks for.
- **Adaptive sync never engaged** for XWayland on this setup.

## gamescope (nested, on its XWayland)

- **Not paced by frames:** a burst about 0.25 ms apart, then one block in acquire for the rest of the cycle. That's about 720 presents a second for 90 shown. Game time stays exact; the cost is power.
- **The cycle halved to 90 Hz** on a 180 Hz display; the cause is unknown.

## Web

- **`performance.now()` shows bursts; the document timeline doesn't.** The timeline over the same frames reads whole refreshes, and both add up to the same time.
- **The browser's own stalls** (26–42 ms, then a short frame) look like bursts in `performance.now()`, and the timeline smooths them too.
- **Resolution:** Chrome's timeline has 0.1 ms steps. Firefox's has 1 ms steps even when isolated (where `performance.now()` sharpens to 20 µs), with no scheduling jitter. Firefox's rounding stays within 0.5 ms of the refresh it counts.
- **Firefox's timeline runs about 12 ms behind `performance.now()`** (Chrome's 0.3 ms). Mixing the two made fallback ticks fire early and gave the next redraw a short `dt`, until fallback ticks moved onto the timeline's scale. After that fix, a 2.5× frame gives 33 ms then 17 in Firefox, and 33.3 then 16.7 in Chrome.
- **At 180 Hz with adaptive sync,** both browsers keep the timeline on a fixed 180 Hz grid.

## Still to read

- The AMD machine's native runs (closing B0a).
