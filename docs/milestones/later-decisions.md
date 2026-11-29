# Later: decisions

Work with no milestone yet. When it gets one, move the entry to that milestone's plan or decisions file. Numbers are never reused; D7 (the Basis format order) was resolved on 2026-11-21. Next number: D18.

## Added from milestone 1 (2026-11-25)

- **D1. Helpful WebGPU error messages,** and checking the `WebGpuUnavailable` variants. Put the hint in the top-level message, since the report prints sources after it. Draft hints, to re-check against current browsers:
  - not enabled: Firefox Nightly, or `dom.webgpu.enabled`; otherwise a recent Chrome;
  - insecure context: HTTPS, or localhost while developing;
  - null adapter on web: Firefox `gfx.webgpu.ignore-blocklist`; Chrome on Linux with AMD, the flags in `../notes/web.md`;
  - no Vulkan adapter on native: update the driver, install the distribution's Vulkan driver, check `vulkaninfo --summary`;
  - a software adapter (`DeviceType::Cpu`), a warning rather than an error: on Chrome on Linux with AMD, the flags in `../notes/web.md`. The diagnostic cart already logs this warning; GEEB doesn't yet *(added 2026-11-26, from milestone 1's third run)*.
- **D2. Whether every uncaptured error should be fatal** in release builds. Decide before the first public release.
- **D3. A separate memory-pressure cart** (a crate under `carts/`, since examples became carts on 2026-11-26), once there are carts to document for.
- **D4. The input-edge docs:** write the cart docs for "pressed means since the previous tick" (the brief's "Edges and relative input") once input exists.
- **D5. Eye adaptation can't rely on subgroups,** because Firefox doesn't offer them.
- **D6. Optional:** a wake-up closure in `WinitMailboxTx`, so the mailboxes can be unit-tested.

## Added from milestone 2 (2026-11-27)

- **D10. Player-facing UI from GEEB,** now that there's no overlay (milestone 2's D8).
  - **Tools shipped inside games:** a game's own binary can run one of GEEB's tool carts instead of the game, chosen by a launch flag on native or a URL parameter on web, so the tool shares the game's `/save/`. That lets shipped games carry a few tools. Each tool is behind its own cargo feature, and some are on by default. Still open: which tools, and which are default; a default tool adds to every game's WASM build, so measure each one's size when it's added.
  - **What this implies for the crates:** GEEB's entry point (`geeb_main!` and the startup it drives) separates from its runtime. Tool carts become library crates that depend on `geeb`, and the entry point assembles the game and the enabled tools, then runs whichever the flag selects. The entry point can't stay in `geeb` itself: `geeb` depending on tool crates that depend on `geeb` would be a cycle, so the entry point and the tool features live in a crate above both. This comes after all the current milestones.
  - **The rebinding tool** is the first: a tool cart that writes the bindings config. A game that wants rebinding in-game implements its own, through a raw input API whose use GEEB's docs discourage.
  - **An on-screen keyboard:** whether GEEB wants one at all. Text input can simply stay unsupported, as it is now.
- **D11. 2D and the depth target** (2026-11-27): GEEB's 2D utilities use and expect a depth target, which the cart owns (milestone 2's D9). They avoid reordering draws by depth, except to cut overdraw. Still to settle with `geeb_draw`: how explicit layers map to depth, and how this reads in `CLAUDE.md`'s principle 5, which says 2D draw order comes from submission order or explicit layers.

- **D12. A depth-target helper** (2026-11-27): carts own their depth targets (milestone 2's D9), so a small utility that creates one at the framebuffer's size is worth including. It's cheap and hard to break. A stencil flag would pick the format: `Depth24PlusStencil8` with stencil (the only combined depth-stencil format in core WebGPU), `Depth32Float` without. It fits the rendering utilities. Nothing in milestone 2 needs it.

- **D13. A frame rate lock** (2026-11-27): an option to cap how often the cart's frames change. It's for 2D games with frame-based sprite animation, and for players on VRR displays who want to stay inside the variable range. It goes later because most of the logic exists: `min_dt` already caps the tick rate.
  - **GEEB still presents as often as it can,** showing the existing frame again between the cart's frames. The framebuffer is never cleared, so a redraw that skips `draw` can still run the present at no cost to the cart.
  - **VRR needs the opposite:** presenting only at the locked rate, so the display's refresh follows it. Disabling Fifo was suggested for this. Worth checking first: the usual VRR setup keeps vsync on and caps the frame rate just below the display's maximum, and `CLAUDE.md` currently fixes GEEB on Fifo.
  Still open:
  - how a lock that isn't a divisor of the refresh rate avoids uneven frame times;
  - how it interacts with milestone 3's `dt` smoothing, whose measurements are the input here;
  - whether frame-based animation is better served by the fixed-step accumulator utility (the brief's "Later"), with the lock only for presentation cadence.

- **D14. Framebuffer sizing modes** (deferred from milestone 2b, 2026-11-27). Milestone 2 builds fixed 640×360 only. The aim is something more generic than width adaptation: options for which axes scale, and whether the image covers or is contained by the window, with custom resolutions in the same design. Constraints carried over from milestone 2:
  - A replaced framebuffer is destroyed and labelled with its generation, so stale views fail loudly. Replacement happens after acquire and before `tick`, so `tick` and `draw` see the same framebuffer.
  - Carts own depth, so a size change needs a cart event, sent before that run's `tick` and never at init. Milestone 2's draft was `FramebufferReconfigured { width, height }`, replacing the brief's `Resized`; it shipped without fields, since the new size comes from the view's texture.
  - Framebuffer dimensions are capped by `max_texture_dimension_2d`.
  - `FramebufferReconfigured` is untested until then *(2026-11-29, from milestone 2b)*: nothing calls `Presenter::reconfigure` while the framebuffer is fixed. Test its delivery with the first sizing mode, or with a diagnostic that triggers a reconfigure.

- **D15. Whether Firefox honours canvas `viewFormats`** (bug 1977241; moved from milestone 2a, 2026-11-27). It decides whether the web can move to hardware sRGB encoding. A rejected configuration shows up as a lost surface on the next acquire (`SurfaceLostRepeatedly` after one recreation); a rejected `-srgb` view is a fatal validation error. Nothing waits on it.

- **D16. Tonemapping** (2026-11-27, from milestone 2's HDR discussion). Not a hard requirement: no milestone or cart depends on GEEB shipping a tonemap utility. If it isn't built when a cart first lights a scene beyond SDR, it's rescheduled, and that cart runs its own pass. This replaces "Khronos PBR Neutral first, ACES later".
  - **Requirements found:** input is linear BT.709 with negatives for wide gamut (milestone 4's D5); output targets the headroom (1.0 on SDR), with one function for SDR and HDR; as authored below a knee; hue-preserving; a path to white for bright saturated light.
  - **Knee with crosstalk** (her design): `out = M⁻¹ · knee(M · c)`.
    - `M` is a crosstalk matrix, as in BT.2446 Method C (and AgX's inset and outset), mixing a fraction α of each channel into the others. The reference default is α = 0.05. WGSL has no matrix inverse, so `M⁻¹` comes from the CPU.
    - `knee` runs per channel: the identity up to the knee, then a soft roll-off (in a perceptual domain such as PQ or log) from about 1.0 to the headroom. The scene peak is a smoothed high percentile (around the 99.9th) of maxRGB from the eye-adaptation histogram, not the frame's maximum, which pumps.
    - Below the knee `M⁻¹ M` is the identity, so output is exactly as authored. Above it, per-channel compression inside the crosstalk whitens highlights. Negatives pass through the identity segment unchanged.
    - To check: hue skew in saturated highlights as α changes; a final clamp of the max channel after `M⁻¹`.
  - **GT7** (Polyphony Digital, SIGGRAPH 2025): shipped in Gran Turismo 7, adopted by BeamNG.drive 0.39, with an MIT-licensed C++ sample of about 500 lines. It works in ICtCp or Jzazbz and covers SDR, scRGB and HDR10.
    - Input is linear BT.2020, and the PQ encode has no guard for negatives (NaN). It needs BT.709 to BT.2020, a clamp or compression to BT.2020, and BT.2020 back to BT.709 afterwards.
    - It's physically scaled (1.0 = 100 nits, with a fixed 250-nit SDR paper white), so paper-white-relative input needs mapping to nits.
    - It has a toe and blends in 40% per-channel, so it's a look rather than as authored.
  - **BT.2390 EETF on maxRGB** (ITU standard; libplacebo's default): a Hermite roll-off in the PQ domain, 1:1 below the knee.
    - maxRGB scaling keeps colour ratios, negatives included, and no BT.2020 channel can exceed the BT.709 maximum, so the peak holds on PQ output.
    - It needs a source peak (measured as above) and has no path to white. Its ICtCp chroma rule keeps chroma in proportion to intensity, which corrects saturation but doesn't whiten.
  - **Jzazbz shoulder** (GEEB's own, drafted 2026-11-27): a neutral-ish transform that whitens highlights without shifting hue.
    - Front end: BT.709 to BT.2020 (milestone 4's D5), clamp what's still negative, scale by paper white to absolute nits, then XYZ to Jzazbz (constants from Safdar et al. 2017).
    - Lightness: a hyperbolic shoulder on Jz, `j_out = j_peak − span² / (j − j_knee + span)` with `span = j_peak − j_knee`. It has slope 1 at the knee and approaches the peak, so it needs no measured scene peak. `j_knee` and `j_peak` are the Jz of grey at `knee × P` and `H × P` nits, computed on the CPU. Proposed knee: about 0.75 × paper white, fixed, so content below it is identical on every display.
    - Chroma: az and bz are scaled together, so the hue angle is exactly preserved. The scale is `j_out / j` (keeps saturation, as BT.2390's chroma rule does) times `1 / (1 + whiten × lost)`, where `lost = (j − j_out) / span`. SDR's small span whitens strongly and HDR's large span gently, from one formula.
    - Lightness and chroma are continuous with continuous slope at the knee, and the transform is the identity below it.
    - Back end: Jzazbz to BT.2020 to BT.709, divided by paper white, then a gamut clip mixing toward grey of the same luminance until every channel is within 0 and the headroom.
    - To check: bright blues (Jzazbz shifts the blue primary's hue angle); the `whiten` strength, by eye; f32 precision at very low luminance. A Rust reference with unit tests can check the identity below the knee, hue preservation, monotonicity, continuity and the asymptote.
  - **Set aside:** Khronos PBR Neutral (its spec requires non-negative BT.709 input; SDR only, with no HDR use found); the ACES 1.x fits (hue skews; SDR curves); ACES 2.0 and OpenDRT (heavy to port; OpenDRT's licence unchecked); SomewhatBoringDisplayTransform (exponential blow-up on negative input; SDR only); Tony McMapface (a LUT, SDR only); Frostbite's display mapping (method published, no reference code).
  - **Decider:** the PS1 corridor cart (`carts.md`), the first with real lighting, tries the candidates on GEEB's content and HDR setup.

- **D17. Sharp bilinear for fractional upscaling** (2026-11-28, from milestone 2b). The present's `integer_scale` flag becomes a player option, and with it off, nearest sampling draws texels of uneven widths (2 and 3 pixels alternating at 2.5×). Sharp bilinear keeps each texel's interior nearest and blends only a one-pixel band at its edges, so texels stay even with almost no blur. It's a small shader change, but needs its own pipeline or a second override, since the integer and fallback paths should keep the current sampling.
  - **`calculate_viewport` moves to integers at the same time** *(2026-11-29, from milestone 2b)*, returning a `Viewport` struct rather than a four-element tuple, since named fields read better in tests. The sizes are `u32`, and the `f32` version needed the round-before-centre fix because `f32` can land just below the surface size.
    - The integer scale is `min(dw / sw, dh / sh)`.
    - The fallback is width-limited when `dw × sh <= dh × sw`, giving `(dw, (dw × sh + sw / 2) / sw)`, and the mirror case otherwise. That's exact by construction.
    - The sweep tests in `present/tests.rs` check properties rather than `f32` details, so they mostly carry over.

## Open suggestions, not yet decided

- **D8. MikkTSpace:** name one crate, either `bevy_mikktspace` or the pure-Rust `mikktspace` port.
- **D9. A `cargo-deny` ban on multiple `glam` versions,** to catch a Kira/parry split early.
