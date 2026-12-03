# B0: remaining work

Everything left in B0 (frame timing; milestone 3 before the rename). **B0a** (measuring the loop) closed on 2026-12-03, and **B0b** (frame statistics) is current. Each part lists its work in the order it has to happen.

The plan is [b0-frame-timing.md](docs/milestones/b0-frame-timing.md), the decisions [b0-decisions.md](docs/milestones/b0-decisions.md), and Claude's findings [b0-claude.md](docs/milestones/b0-claude.md). Updated 2026-12-03. The code wins wherever this disagrees with it.

Who does what: **hers** is runtime code and running things; **Claude's** is tests, docs, the timing cart, and reading the logs.

## Done so far

- **`PresentSettings::maximum_frame_latency`**, clamped to 1 or 2 by one shared function, with its tests. The default stays 2.
- **`FrameTiming`**, in `runtime/frame_timing.rs`, with docs and tests.
- **The timing cart,** run on NVIDIA native, XWayland, gamescope, and Firefox and Chrome. It uses GEEB's defaults.
- **The web tick's timestamp** from the document timeline, with the fallback tick on its scale and `TickClock`'s clamp.
- **`max_dt` defaults to 53 ms.**
- **Tests run (2026-12-03):** `cargo test -p geeb` (33, `FrameTiming`'s and `TickClock`'s included) and `cargo test -p timing` (18) pass. Clippy is clean on native and wasm, so the `unused_self` expectation on native `FrameClock::read` is met.
- **Moved out:** everything else B0a planned is in "Later" in [overview.md](docs/milestones/overview.md), the AMD runs included (2026-12-03), and the first frame's pipeline build is in B8.

## B0b: frame statistics (current)

### Runtime work (hers)

1. [ ] **A representative average frame time** ([b0-frame-timing.md](docs/milestones/b0-frame-timing.md)): elapsed time over frame count, over about the last second, from the same stamps as `dt`, in a `#[non_exhaustive]` struct with room for the lows. Engine code, not behind `diagnostics`. Every run that presents counts, draw-only runs included; fallback ticks don't; an interval with an idle fallback tick is skipped. The idle check compares `Timestamp`s, so a present's return is stamped as one too.

### Claude's work

1. [ ] **Tests and docs** for the frame statistics: the average against a known sequence, idle intervals skipped while a hitch's interval counts, draw-only runs counted.
2. [ ] **The timing cart logs the average** beside its intervals, and the two agree.

## Closing B0 (after B0b)

1. [ ] Findings from [b0-claude.md](docs/milestones/b0-claude.md) that later work needs (the burst and pacing measurements) move into [hitch-compensation.md](docs/notes/hitch-compensation.md) and the winit and web notes, and the hitch note's link to it goes.
2. [ ] **Rename `geeb_wgpu` to `geeb-core-wgpu`** (hers), following [crates.md](docs/crates.md), before B1 adds dependents.
3. [ ] [overview.md](docs/milestones/overview.md) gets B0's line under "Done"; the three `b0-*` files are deleted (their decisions are already in [loop.md](docs/design/loop.md)); [index.md](docs/index.md) moves the current milestone to B1.
