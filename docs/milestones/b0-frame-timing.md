# B0: frame timing

**Question:** what do real frame intervals look like on native and web, how much smoothing does `dt` need, and how should the loop treat long blocks?

**Answer so far:** `dt` needs no smoothing yet. Wayland's frame callbacks pace the loop at fixed rates, catch-up bursts follow slow frames with adaptive sync and on XWayland, and the web's document timeline removes them. Hitch compensation waits for a real workload.

**Goal:** steady pacing, not low latency. A couple of frames of latency is fine; bursts followed by stalls aren't.

**Status:** B0a in progress (from 2026-11-30); B0b next, which closes the milestone. What's left is in [todo.md](../../todo.md).

## Built

- The timing cart, with runs on NVIDIA (native Wayland at 60 and 180 Hz, with and without adaptive sync; XWayland; gamescope) and in Firefox and Chrome.
- `FrameTiming` for carts, behind `diagnostics`.
- `PresentSettings::maximum_frame_latency`.
- Web tick times from the document timeline, with fallback ticks on its scale.
- `max_dt` at 53 ms.

## B0a: measuring the loop

Closes when:

- The pending tests run (`cargo test -p timing`, `cargo test -p geeb`) and pass.
- The AMD machine's native run is read: 60 Hz fixed, 240 Hz fixed, 240 Hz with adaptive sync. Is any NVIDIA behaviour driver-specific, and where does Mesa's wait land?
- The frame latency clamp is one shared function.

## B0b: frame statistics

- **A representative average frame time:** elapsed time over frame count, over about the last second, from the same stamps as `dt`. It goes in a `#[non_exhaustive]` struct with room for the 1% and 0.1% lows.
- **Engine code,** not behind `diagnostics`. It only reports, and never touches the loop or `dt`.
- **What counts:** every run that presents, draw-only runs included. Fallback ticks don't count. An interval containing an idle fallback tick (at least half of `max_dt` after the previous present returned) is skipped, so hidden stretches never reach the average, while a hitch's long interval still counts.
- **Checked** against the timing cart's logged intervals.
