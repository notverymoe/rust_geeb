# Milestone 2: working notes

Claude's to-do list for milestones 2a and 2b, started 2026-11-26. The code overrules these notes. Decisions go in `02-decisions.md` (next number D11). Items marked *(proposed)* are Claude's suggestions, and hers to decide.

**Scope (2026-11-27):** fixed 640×360 throughout. Framebuffer sizing modes are deferred (`later-decisions.md`, D14), as is the Firefox `viewFormats` check (D15).

## The code at milestone 1's end

Read 2026-11-27.

- `WgpuCtx::acquire(&mut self) -> Result<Acquire<'_>, AcquireError>` returns a `Frame<'_>` that borrows the context mutably (wgpu #9277).
- `UnconfiguredSurface::configure` picks `Bgra8Unorm` or `Rgba8Unorm` (no `view_formats`, `SurfaceColorSpace::Srgb`, Fifo, latency 2), and panics if neither is offered. `WgpuCtx::resized` reconfigures straight away; a suboptimal frame's reconfigure already waits for the next acquire.
- `PresentState` holds the 640×360 `Rgba16Float` framebuffer, the layouts, the bind group and the pipeline. It rebuilds the pipeline on a format change but can't rebuild the bind group (its layout is a local). The shader encodes sRGB and stretches with `textureLoad`.
- `CartCtx::framebuffer(&self) -> &'a wgpu::TextureView` lends the framebuffer's view.

## Milestone 2a: presentation paths

1. [ ] **Split `PresentState`:**
   - `Framebuffer`: the texture, view and a generation counter. It lives as long as the GPU, with no depth target (D9).
   - `Presenter`: layouts and shader created once; the bind group tagged with a generation, the pipelines with the `PresentTarget` (D7). `record` rebuilds whatever is stale.
   - One bind group layout for every present pipeline: a filterable texture and a filtering sampler (2b's bilinear path uses the sampler).
2. [ ] **Encoding by surface format** (D6): one shader, with an `override` constant for the shader encode.
3. [x] **Unit tests for `select_format`** in `geeb_wgpu/src/surface/tests.rs` (drafted 2026-11-28): native, web in both preferred orders with a trailing `Rgba16Float`, Android, both channel orders within one level, a leading wide format, and no 8-bit format.
   - [x] The diagnostic cart's test pattern (`carts/diagnostics/src/pattern.rs`, drafted 2026-11-28) copies into the framebuffer, which has `COPY_DST` from 2026-11-28.
4. **Runs** (she runs them, Claude reads the logs):
   - [x] a texture uploaded in `init` survives the `destroy` and `create` steps (2026-11-28: the test pattern, on native, Firefox and Chrome);
   - [x] linear 0.2159 reads 128 in a screenshot (55: not encoded; 188: encoded twice), plus a grey ramp and a dark gradient, in Firefox, Chrome and native. 0.2159 is the exact decode of 128/255, so it sits mid-step; the earlier 0.2140 encodes to 127.50 and was a coin toss between 127 and 128 (corrected 2026-11-27).
     - 2026-11-28, Spectacle on KWin, HDR off: native (hardware encode) and Firefox (shader encode) read 0, 128, 255, 255; Chrome reads 0, 127, 255, 255. The ramp and gradient look right on all three, and all nine script steps pass in both browsers, with no `dt` misses in the soak.
     - Chrome's 127 comes from Chrome, not GEEB: a plain `#808080` page also reads 127 there (confirmed 2026-11-28; noted in `docs/notes/web.md`).
     - The one unwatched `dt` miss in both web logs came from the cart reading its clock before building the pattern (fixed 2026-11-28).
5. **Closing:**
   - [x] 2a's answer goes into the brief's "Measured results", and D10 replaces the brief's round-trip test line (2026-11-28);
   - [x] `index.md` names 2b (2026-11-28).

## Milestone 2b: scaling and resizing

1. [ ] **The test pattern first:** a one-pixel checkerboard with a one-pixel border in the diagnostic cart.
2. [ ] **The layout as a pure function:** the physical size and the fixed size in; the scale or the fallback, the image size and the offsets out. `s = min(floor(W / 640), floor(H / 360))`, and `s == 0` takes the bilinear fallback at `min(W / 640, H / 360)`.
3. [ ] **Layout unit tests** (Claude drafts them):
   - exact multiples, 720p to 2160p;
   - KWin at 125% (2400×1350: scale 3, offset 240, 135) and 150% (2880×1620: scale 4, offset 160, 90);
   - remainders on one axis, and odd remainders;
   - just under 640×360 on each axis;
   - zero size.
4. [ ] **Letterboxing through the viewport:** a whole-pixel rectangle, a black clear and the existing triangle, with no uniforms. The bilinear fallback pipeline uses the same viewport.
5. [ ] **Deferred resize** (D3): `resized` stores the size, and `acquire` applies it before `handle_suboptimal` and the `Outdated` retry, through the same computation as the first configure.
6. [ ] **The canvas clamp** in `geeb_wgpu`, plus a unit test if it's GEEB's own function. wgpu 30.0.2's WebGPU `configure` sets the canvas's backing size from the configuration (read 2026-11-27).
7. **Runs:**
   - [ ] resizing through each scale step, and into the fallback and back. Before letterboxing, with the stretched present (2026-11-28): nearest when larger than 640×360 and bilinear when smaller both confirmed, so the single sampler works and only the layout is left to check;
   - [ ] KWin at 125% and 150% on the NVIDIA machine, plus one spot check on the AMD machine;
   - [ ] browser zoom in Firefox and Chrome, including 500% on a 1920-CSS-pixel window.
8. **Closing:**
   - [ ] 2b's answer goes into "Measured results", and D3, D6, D7, D9 and D10 into the brief;
   - [ ] the *(Milestone 2)* markers come out of the brief and `CLAUDE.md`;
   - [ ] `index.md` names milestone 3, and this file is deleted.
