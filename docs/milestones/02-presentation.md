# Milestone 2: presentation

**Question:** does the virtual framebuffer look right on every platform and scale factor?

**Status:** not started.

**Builds on:** 1.

**Dependencies:** none new.

## Done when

- The virtual framebuffer works: fixed 640×360 with letterboxing, width adaptation, the bilinear fallback below 640×360, and the sRGB-encoding option. It survives surface recreation.
- A texture uploaded before a surface recreation is drawn again afterwards.
- Output stays pixel-exact at fractional scale factors: KWin at 125% and 150%, and browser zoom on web, where the canvas's backing size matches device pixels exactly.
- At high browser zoom, the canvas's backing size is clamped to the device's `max_texture_dimension_2d`, or winit is shown to clamp it already. 1920 CSS pixels at 500% is 9600 device pixels, against a default limit of 8192. *(From milestone 1, 2026-11-24; unverified.)*
- The optional depth target is created on first use and resized with the framebuffer.

This confirms the `Rgba16Float` framebuffer and the optional depth target work in practice.
