# Milestone 2b: scaling and resizing

**Milestone 2's question:** does the virtual framebuffer look right on every platform and scale factor?

**This part's subgoal:** the framebuffer stays pixel-exact at every window size and scale factor.

**Status:** in progress, from 2026-11-28.

**Builds on:** 2a.

**Dependencies:** none new.

Milestone 2 was split into 2a and 2b on 2026-11-27. Both share `02-decisions.md` and `02-claude.md`.

Framebuffer sizing modes (width adaptation, custom resolutions, replacement) were deferred on 2026-11-27 (`later-decisions.md`, D14), so the framebuffer stays a fixed 640×360 for all of milestone 2.

## Done when

- Fixed 640×360 is integer-scaled and letterboxed in whole pixels (D9), with the bilinear fallback below 640×360.
- Output stays pixel-exact at fractional scale factors: KWin at 125% and 150%, and browser zoom on web, where the canvas's backing size matches device pixels exactly.
- At high browser zoom, the size GEEB configures, which wgpu 30 sets as the canvas's backing size, is clamped to the device's `max_texture_dimension_2d`. 1920 CSS pixels at 500% is 9600 device pixels, against a default limit of 8192. *(From milestone 1, 2026-11-24; who sets the backing size checked in wgpu's source, 2026-11-27.)*
- A resize is applied before the next acquire, through the same size computation as the first configure (D3).

This confirms the `Rgba16Float` framebuffer works in practice at every window size.
