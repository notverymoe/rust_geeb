# Milestone 2b: scaling and resizing

**Milestone 2's question:** does the virtual framebuffer look right on every platform and scale factor?

**This part's subgoal:** the framebuffer stays pixel-exact at every window size and scale factor.

**Status:** done, 2026-11-28 to 2026-11-29, which closes milestone 2. The answer is in the brief's "Measured results".

**Builds on:** 2a.

**Dependencies:** none new.

Milestone 2 was split into 2a and 2b on 2026-11-27. Both share `02-decisions.md`.

Framebuffer sizing modes (width adaptation, custom resolutions, replacement) were deferred on 2026-11-27 (`later-decisions.md`, D14), so the framebuffer stays a fixed 640×360 for all of milestone 2.

## Done when

- [x] Fixed 640×360 is integer-scaled and letterboxed in whole pixels (D9), with the bilinear fallback below 640×360.
- [x] Output stays pixel-exact at fractional scale factors: KWin's 132.5% on the NVIDIA machine, in place of the 125% and 150% planned, and browser zoom on web, where the canvas's backing size matches device pixels exactly. The spot check on the AMD machine moved to milestone 4.
- [x] The size GEEB configures, which wgpu 30 sets as the canvas's backing size, is clamped to the device's `max_texture_dimension_2d`. Zoom alone never reaches the limit, so the clamp was checked with the limit lowered to 1024. *(From milestone 1, 2026-11-24; who sets the backing size checked in wgpu's source, 2026-11-27.)*
- [x] A resize is applied before the next acquire, through the same size computation as the first configure (D3).

This confirms the `Rgba16Float` framebuffer works in practice at every window size.
