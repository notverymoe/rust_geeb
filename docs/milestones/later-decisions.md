# Later: decisions

Work with no milestone yet. When it gets one, move the entry to that milestone's plan or decisions file. Numbers are never reused; D7 (the Basis format order) was resolved on 2026-11-21. Sharp bilinear was D17 until 2026-11-29, when it became D19, after milestone 3's entries were numbered D17 and D18 in a separate copy. Next number: D23.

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
  - **A sample count too** *(2026-12-01, with D22)*: a depth target must match its colour attachment's sample count, so with MSAA the helper takes one (1 or 4).

- **D13. A frame rate lock** (2026-11-27): an option to cap how often the cart's frames change. It's for 2D games with frame-based sprite animation, and for players on VRR displays who want to stay inside the variable range. It goes later because most of the logic exists: `min_dt` already caps the tick rate.
  - **GEEB still presents as often as it can,** showing the existing frame again between the cart's frames. The framebuffer is never cleared, so a redraw that skips `draw` can still run the present at no cost to the cart.
  - **VRR needs the opposite:** presenting only at the locked rate, so the display's refresh follows it. Disabling Fifo was suggested for this. Worth checking first: the usual VRR setup keeps vsync on and caps the frame rate just below the display's maximum, and `CLAUDE.md` currently fixes GEEB on Fifo.
  Still open:
  - how a lock that isn't a divisor of the refresh rate avoids uneven frame times;
  - how it interacts with raw `dt` (milestone 3 ships no smoothing, its D4), with milestone 3's interval measurements as the input here;
  - whether frame-based animation is better served by the fixed-step accumulator utility (the brief's "Later"), with the lock only for presentation cadence.

- **D14. Framebuffer sizing modes** (deferred from milestone 2b, 2026-11-27). Milestone 2 builds fixed 640×360 only. The aim is something more generic than width adaptation: options for which axes scale, and whether the image covers or is contained by the window, with custom resolutions in the same design. Constraints carried over from milestone 2:
  - A replaced framebuffer is destroyed and labelled with its generation, so stale views fail loudly. Replacement happens after acquire and before `tick`, so `tick` and `draw` see the same framebuffer.
  - Carts own depth, so a size change needs a cart event, sent before that run's `tick` and never at init. Milestone 2's draft was `FramebufferReconfigured { width, height }`, replacing the brief's `Resized`; it shipped without fields, since the new size comes from the view's texture.
  - Framebuffer dimensions are capped by `max_texture_dimension_2d`.
  - `FramebufferReconfigured` is untested until then *(2026-11-29, from milestone 2b)*: nothing calls `Presenter::reconfigure` while the framebuffer is fixed. Test its delivery with the first sizing mode, or with a diagnostic that triggers a reconfigure.
  - **D22's layers may be this generic design** *(2026-12-01)*: the scene layer takes the sizing modes, and the UI layer stays fixed.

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
  - **Decider:** the lit scene cart (`carts.md`), the first with real lighting, built when the tonemappers are evaluated, tries the candidates on GEEB's content and HDR setup. *(It was the PS1 corridor cart until 2026-12-01; the corridor stays unlit.)*

- **D19. Sharp bilinear for fractional upscaling** (2026-11-28, from milestone 2b; numbered D17 until 2026-11-29). The present's `integer_scale` flag becomes a player option, and with it off, nearest sampling draws texels of uneven widths (2 and 3 pixels alternating at 2.5×). Sharp bilinear keeps each texel's interior nearest and blends only a one-pixel band at its edges, so texels stay even with almost no blur. It's a small shader change, but needs its own pipeline or a second override, since the integer and fallback paths should keep the current sampling.
  - **`calculate_viewport` moves to integers at the same time** *(2026-11-29, from milestone 2b)*, returning a `Viewport` struct rather than a four-element tuple, since named fields read better in tests. The sizes are `u32`, and the `f32` version needed the round-before-centre fix because `f32` can land just below the surface size.
    - The integer scale is `min(dw / sw, dh / sh)`.
    - The fallback is width-limited when `dw × sh <= dh × sw`, giving `(dw, (dw × sh + sw / 2) / sw)`, and the mirror case otherwise. That's exact by construction.
    - The sweep tests in `present/tests.rs` check properties rather than `f32` details, so they mostly carry over.

## Added from milestone 3 (2026-11-29)

- **D17. Revisiting `dt` snapping** (from milestone 3's D4). Frame-time reporting, the other half of this entry, moved to milestone 3 on 2026-12-01 as frame statistics, now milestone 3c's plan. Snapping is deferred with D21, until carts with real workloads show whether raw `dt` stutters visibly.
  - **Estimator:** a window of recent post-acquire redraw timestamps, with the number of refresh periods each gap covered (1, or more after a missed vblank). The period is the window's elapsed time divided by its period count. Clock quantisation telescopes away, leaving only the two endpoints' rounding (about 0.03 ms for a 1 ms clock over 60 periods); an EWMA of individual intervals keeps more of each read's error.
  - **Ambiguity:** a cart running steadily at half rate locks onto twice the refresh period, which is harmless. On native, the monitor's nominal rate can break the tie when gaps mix one and two periods.
  - **If snapping is revisited** (only if a cart shows visible stutter from raw `dt`): snap to whole multiples of the estimated period, and track the accumulated raw-minus-snapped residual. A residual past about half a period means the lock is wrong, so drop it and pass raw `dt` through; that guards against the speed-up failure reported against Godot's delta smoothing. Paying the residual back is optional. VRR never locks.
  - **Firefox first** (2026-12-01): the document timeline is a fixed grid rounded to 1 ms. Both browsers kept a fixed grid even with adaptive sync, and the rounding is under half a period at every rate GEEB targets, so counting refreshes there can't lock wrong. Behind `Timestamp::now_animation` (milestone 3's D10), it adds no branch to engine logic. Firefox's rounding is 18% of an interval at 180 Hz: game time never drifts more than 0.5 ms, but the frame-to-frame step varies that much.
- **D18. Present timing on native** (from milestone 3's D6). The proper fix for catch-up bursts: `dt` comes from when frames are actually shown, as in Unity 2020.2, not from CPU timestamps. Hitch compensation (D21) is the fallback, if it's built. Web doesn't need it: there, milestone 3's D10 already takes `dt` from the document timeline, which counts refreshes.
  - **The extension:** `VK_EXT_present_timing`, with `VK_KHR_present_id2`, shipped in Vulkan 1.4.335 (November 2025). It gives per-present timing feedback, the display's refresh duration, and target present times. Mesa's WSI support was merged for 26.1, on X11 and Wayland; NVIDIA ships it. Android adds it in Android 17 (API 37); older devices may have `VK_GOOGLE_display_timing`.
  - **wgpu** doesn't seem to expose it (unverified). It would ride milestone 4's hal path: `geeb_vk_hdr` enables the device extensions, and a `platform/` crate reads the feedback. The swapchain needs `VK_SWAPCHAIN_CREATE_PRESENT_TIMING_BIT_EXT` at creation, and wgpu creates the swapchain, so check first whether the hal lets a crate set that flag; that's likely the hard part. Upstreaming to wgpu, as for HDR metadata, is the alternative.
  - **The present call too** *(unverified; check the spec)*: as far as known, present IDs (`VkPresentId2KHR`) and timing requests go in `vkQueuePresentKHR`'s pNext chain, which wgpu-core builds, so the hal path alone may not be enough and upstreaming may be required. `VK_KHR_present_wait` needs present IDs too. Raise it upstream early: upstream lead times are long. *(2026-12-01.)*
  - **Worth implementing even if `dt` doesn't use it at first** (2026-12-01): real display times would confirm or refute the inference D21 rests on (a burst frame is shown a refresh after the slow one), and give frame statistics (milestone 3c) a display-side series beside their app-side one. 3c's numbers are acquire to acquire on native, so catch-up bursts show there as short frames that the display spaces a refresh apart.
  - **Wayland sooner, maybe** *(unverified)*: `wp_presentation` feedback, requested through a `platform/` crate on winit's `wl_surface` just before the present. The request applies to the surface's next commit, which the WSI makes inside `vkQueuePresentKHR`; whether the feedback attaches to that commit is unchecked, NVIDIA's WSI especially. Milestone 4's `geeb_wayland_color` already talks to the surface, so it would live there. Windows has nothing equivalent under Vulkan, and web doesn't need it (the timeline follows refreshes). *(2026-12-01.)*
  - **Not a fence:** a GPU fence gives render completion, not scanout, and burst frames complete back to back too. It would answer a different question, whether a cart is GPU-bound. *(2026-12-01.)*
  - **What it could replace:** the reported refresh duration could stand in for D21's estimated average on native. Target present times could pace frames on output as well as measure them.
  - **Inputs:** milestone 3 logs whether the Linux drivers expose it, and milestone 6 does the same on the Android device.
- **D20. Render-ahead: GEEB's own frame queue** (2026-11-30, from milestone 3's timing runs). GEEB renders up to N frames ahead into a queue of virtual framebuffers, and presents the oldest, in order, on each `RedrawRequested`. Hypothetical; evaluate it once D18 lands.
  - **What it buys:** a frame up to about N + 1 intervals long doesn't miss a refresh, which D21 can't do (D21 only corrects `dt` after a miss). GEEB, not the WSI, sets the queue's depth. And the loop stops rendering when the queue is full, which would end the wasted frames under gamescope where something paces the presents.
  - **With wgpu's frame latency at 1** (her point): the WSI's own queue shrinks to its minimum, so GEEB's queue is most of the depth on every platform and behaviour is more consistent. Caveat, measured: XWayland still queued two frames at latency 1 (milestone 3's first runs), so 1 doesn't guarantee a single queued frame on every WSI.
  - **What it costs:** a refresh of input latency per queued frame, paid on every frame (16.7 ms at 60 Hz for N = 1). A queue of 640×360 `Rgba16Float` framebuffers is cheap (1.8 MB each).
  - **Pacing:** only Wayland (winit's frame callbacks) and web (`requestAnimationFrame`) give a `RedrawRequested` that's paced. On X11 (including gamescope's XWayland) and Windows, it arrives straight after `request_redraw`, and the swapchain's blocking acquire is the only pacing. The design has to work there without a second code path.
  - **The hard part is `dt`:** a frame rendered ahead must be stamped with the time it will be shown, or back-to-back renders filling the queue reproduce the catch-up bursts. Predicting that needs the refresh period, which adaptive sync doesn't have. D18's present timing (refresh duration, feedback and target present times) makes it computable rather than estimated, as Android's Frame Pacing library does with display timing. Without D18 it's D21's estimate again, needing to be right on every frame.
  - **Decide:** whether the latency is worth it for carts that rarely miss a refresh. If so, it might be a cart opt-in rather than the default.
- **D21. Hitch compensation** (milestone 3's D6, deferred 2026-12-01). `dt` stays raw except on the catch-up ticks after the loop falls behind the display, where a floor stops them getting a tiny `dt`; the time the floor adds is paid back later. It was designed and partly measured in milestone 3, then deferred with D17's snapping: every measurement so far is an artificial wait on an idle GPU, with no real GPU load or event processing, and tuning about ten constants against that risks fitting the wrong thing.
  - **Revisit** once a cart with a real workload shows catch-up bursts, and once Windows has been measured. D18 may replace most of it on native.
  - *(Proposed:)* if it's built, start with lateness, the floor, `depth` and the pacing gate, and add the armed average, repayment and the extra disarm rules only if traces show they earn their place.
  - **Detail:** the full design, the retired 3b plan (the replay harness, its tests, the idle tick cadence) and milestone 3's findings are in `../notes/detail/hitch-compensation.md`. The timing cart's logs (`target/timing/`) are its replay input.

## Added from discussion (2026-12-01)

- **D22. A layered framebuffer, and MSAA** (2026-12-01; her idea). The framebuffer splits into two layers, which the present composites.
  - **Scene layer:** 3D, or a 2D game's world. It has its own size, opt-in 4× MSAA, and its own upscale filter: integer nearest, sharp bilinear (D19) or bilinear.
  - **UI layer:** fixed 640×360, always integer-scaled and pixel-exact, composited over the scene layer with premultiplied alpha.
  - **Why:** MSAA and smooth upscaling suit 3D, while UI and pixel art keep the pixel-exact guarantee. It also turns `CLAUDE.md`'s tonemapping seam (a pass between scene and UI, so UI is never tonemapped) into GEEB's structure rather than a cart convention.
  - **Relation to D14:** the scene layer is where D14's sizing modes would live. Either way, it changes `CLAUDE.md`'s principle 6 (the framebuffer and the present are GEEB's only fixed pieces) and the brief's framebuffer section, so it's a brief change once decided.
  - **MSAA alone needs no layers:** carts own their passes, so a cart can already render into its own 4× target and resolve into the framebuffer. A helper that creates the multisampled colour and depth targets (with D12) is the cheap first step.
  - **Facts for MSAA:**
    - WebGPU allows only sample counts 1 and 4. wgpu allows others on native only through adapter-specific format features, so 4 is the portable count.
    - `Rgba16Float` supports MSAA in core WebGPU, but not in compatibility mode. Compatibility mode is opt-in, and GEEB doesn't target it.
    - **HDR resolve** *(her point)*: a hardware resolve averages linear values before any tonemap, so one overbright sample dominates its pixel. An edge between a highlight and a shadow resolves to nearly the highlight, and looks aliased again once tonemapped. The usual fix is a custom resolve that weights each sample by `1 / (k + max(r, g, b))` and divides by the sum of the weights (Karis, "Tone mapping", 2013). Its output stays linear, so D16's tonemap remains a separate pass; `k` sets where the weighting starts to bite, such as paper white (1.0) or the exposure.
      - **What it costs:** the shader reads each sample of a `texture_multisampled_2d` with `textureLoad`, so the multisampled texture needs `TEXTURE_BINDING` and has to be stored. That gives up the on-chip resolve on tiled GPUs.
      - **So:** the hardware resolve for content within the headroom, and the weighted resolve as an opt-in for scenes with strong highlights.
    - Cost at 640×360: 7.4 MB for 4× `Rgba16Float` colour, and 3.7 MB for 4× `Depth32Float`. On tiled mobile GPUs, resolving in the pass and storing the multisampled attachments with `StoreOp::Discard` keeps most of the work on-chip *(whether wgpu backs them with lazily allocated memory is unverified)*.
    - MSAA smooths geometry edges only. Texture aliasing needs mipmaps and anisotropic filtering, and alpha-tested cutouts need alpha-to-coverage (`../notes/retro-rendering.md`).
  - **Still open:**
    - What the present costs with two layers: one more full-screen sample, with both layers going through the HDR mapping (the UI at paper white).
    - How `draw` gets two views, and whether `FramebufferReconfigured` reports per layer.
    - Whether 2D carts use the same split (the world in the scene layer, UI on top), which seems natural.

## Open suggestions, not yet decided

- **D8. MikkTSpace:** name one crate, either `bevy_mikktspace` or the pure-Rust `mikktspace` port.
- **D9. A `cargo-deny` ban on multiple `glam` versions,** to catch a Kira/parry split early.
