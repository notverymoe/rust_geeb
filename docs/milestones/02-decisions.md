# Milestone 2: decisions

Shared by milestones 2a and 2b. Outcomes not yet recorded in the brief or the plans; delete an entry once it's recorded elsewhere. Numbers are never reused. Next number: D11.

Recorded elsewhere: D1 (the canvas clamp) in 2b's plan; D2 (the framebuffer is always linear) and D8 (no GEEB overlay) in the brief and `CLAUDE.md`, marked *(Milestone 2)* until the milestone closes; D10 (no sRGB round-trip test) in the brief on 2026-11-28, when 2a closed. D4, D5 and most of D3 moved to `later-decisions.md` (D14) on 2026-11-27, or are now in 2b's plan and the code.

## D3: surface configuration (2026-11-27)

- One function builds every surface configuration, from the surface's capabilities and the size. Nothing else mutates it.

## D6: who encodes sRGB (2026-11-27)

- The surface's format list decides, not the platform: an 8-bit `*Srgb` format where one is offered, so the hardware encodes (desktop Vulkan, most Android surfaces); otherwise an 8-bit unorm format, and the present shader encodes (the web canvas).
- No `view_formats` until Firefox's canvas support is confirmed (`later-decisions.md`, D15).
- The shader's curve is the exact inverse of the hardware's sRGB decode.
- This replaces the brief's "SDR output" bullet.

## D7: the present target (2026-11-27)

- `PresentTarget`, an opaque type from `geeb_wgpu` (named on 2026-11-27; drafted as "the output key"): the view format, and who encodes as an exhaustive enum, so milestone 4's encodings fail to compile in the present until they're handled.
- Only surface configuration creates one, and `Frame` carries it. The presenter rebuilds its pipelines when it changes. Carts never see it.

## D9: depth and letterboxing (2026-11-27)

- GEEB provides no depth target; carts create their own at the framebuffer's size. This replaces the brief's "Depth" bullet.
- Letterbox offsets are `floor((W - w * s) / 2)`, so an odd pixel goes to the right or bottom bar. The bars are black.
