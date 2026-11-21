# Milestone 2: working notes

Claude's to-do list and notes for milestone 2, started 2026-11-26. The code overrules these notes. Decisions go in `02-decisions.md` (next number D2) until the brief or the plan records them.

Everything marked *(proposed)* is Claude's suggestion, and hers to decide.

## Open questions

Settle these before the code they shape.

- **Width adaptation's width.** With the height at 360 and the scale `s = floor(H / 360)` in physical pixels, the width is `floor(W / s)`, leaving under `s` pixels of letterbox. Does it need a minimum (640, so the fixed layout still fits) and a maximum (a cap for ultrawide windows)?
- **Where the bilinear fallback starts.** In fixed mode, `s = min(floor(W / 640), floor(H / 360))`, and `s == 0` means the fallback: scale by `min(W / 640, H / 360)`, bilinear, letterboxed. In width-adaptive mode below 360 tall, does the width stay at 640, or keep following the window?
- **Letterbox offsets in whole pixels.** *(proposed: `floor((W - w * s) / 2)`, so the image lands on the pixel grid and an odd remainder goes to the right or bottom bar. Black bars for now.)*
- **One present shader or two.** The integer path can read the framebuffer with `textureLoad` at integer coordinates, with no sampler and nothing to filter. The bilinear fallback needs a sampler (`Rgba16Float` is filterable in core WebGPU). One shader with a branch keeps one pipeline; two pipelines keep each shader trivial. Either is cheap to change later.
- **The depth format.** *(proposed: `Depth32Float` by default. It's core WebGPU everywhere and has no stencil. `Depth24Plus` lets the implementation pick the precision, and can't be a copy source. A stencil format only if a cart asks for one.)*
- **Who sets the canvas's backing size.** `../notes/winit.md` says winit reports exact device pixels but doesn't set the backing size. wgpu's WebGPU backend may set it in `configure` *(unverified for wgpu 30)*. Whichever does decides where the `max_texture_dimension_2d` clamp goes, so check the source before writing it.

## Tier 1: unit tests

Claude drafts these once the names exist.

- [ ] **The scale and letterbox computation,** if it's a pure function (physical size in; scale, image size, offsets and the fallback flag out). Cases:
  - exact multiples: 1280×720, 1920×1080, 2560×1440, 3840×2160;
  - KWin's fractional scales as physical sizes: 1920×1080 logical at 125% is 2400×1350 (scale 3, a 1920×1080 image at offset 240, 135), and at 150% is 2880×1620 (scale 4, a 2560×1440 image at offset 160, 90);
  - remainders on one axis only, and odd remainders;
  - just under 640×360 on each axis, which takes the fallback;
  - a zero-size window, which is never configured but shouldn't divide by zero either;
  - width adaptation, including the minimum and maximum once they're decided.
- [ ] **The sRGB round-trip test** from the brief (all 256 8-bit values through linear `f16`), if it doesn't exist yet. Converting to `f16` on stable needs either the `half` crate (a new dev-dependency, small and widely used) or a hand-written conversion, since the `f16` type is still nightly-only *(check its status when writing the test)*.
- [ ] **The canvas clamp,** if it's a function GEEB owns.

## Tier 2: runs for the done-when

She runs these; Claude reads the logs.

- [ ] **A test pattern in the diagnostic cart:** a one-pixel checkerboard with a one-pixel border. Any non-integer scale or half-pixel offset turns it grey or moiré, and a missing border edge shows a clipped letterbox, so it can be judged by eye and in a screenshot.
- [ ] **A texture uploaded in `init` and drawn every frame,** so the existing `destroy` and `create` steps show it survives surface recreation.
- [ ] **Resizing across the boundaries:** through 640×360 into the fallback and back, and through each scale step, in fixed and width-adaptive modes.
- [ ] **Fractional scale factors:** KWin at 125% and 150% on both machines, and browser zoom in Firefox and Chrome. Include 500% zoom on a 1920-CSS-pixel-wide window (9600 device pixels, against the 8192 default limit) for the canvas clamp.
- [ ] **The sRGB-encoding option:** a blended gradient patch drawn in both modes, to see the gamma-space look. The side-by-side comparison is the pixel diorama's job later (`carts.md`).
- [ ] **The depth target:** requested, then resized with the framebuffer, including a width change in width-adaptive mode.

## Closing milestone 2

- [ ] The brief's "Measured results" gets milestone 2's answer, and the decisions here go to the brief or the plan.
- [ ] `index.md` names milestone 3 as current, and this file is deleted.
