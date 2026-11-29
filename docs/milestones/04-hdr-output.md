# Milestone 4: HDR output

**Question:** can GEEB present HDR correctly on each native platform, with the brightness and metadata each driver needs?

**Status:** not started.

**Builds on:** 1, 2.

**Dependencies:** two `platform/` crates, designed 2026-11-21 and not written yet: `geeb_vk_hdr` enables and sends `VK_EXT_hdr_metadata` through wgpu-hal and `ash` 0.38; `geeb_wayland_color` reads the compositor's preferred image description through `wayland-client`, `wayland-backend` and `wayland-protocols`. Neither adds crates to the tree. Research input: `../notes/hdr.md` and `../notes/hdr-platform-crates.md`.

The work is mostly in `geeb_wgpu` (device creation, surface configuration and the present pass), with the cart-facing settings in `geeb`. Upstreaming a metadata API to wgpu runs in parallel, so `geeb_vk_hdr` can be deleted later.

## Done when

- On native, device creation moves to `geeb_vk_hdr`'s hal path behind `request_gpu`, with no change to the startup sequence.
- An HDR colour space is configured and values above 1.0 are drawn on both Linux test machines (Arch with KWin on Wayland, one NVIDIA and one AMD), and on Windows if one is available. `format_capabilities` and `display_hdr_info` are logged on every start.
- The colour space comes from `format_capabilities`: scRGB first, then PQ, and never `PassThrough`.
- Framebuffer 1.0 is drawn next to the desktop's white on each GPU, with scRGB and PQ, to confirm the content reference white each driver declares.
- HDR metadata is sent after every configure. `WAYLAND_DEBUG=client` shows each driver forwarding it, and NVIDIA no longer clips above 1.0.
- The desktop's SDR white, peak and minimum come from the Wayland preferred description on KWin (following the brightness slider and moving between monitors) and from `display_hdr_info` on Windows (polled, not read every frame).
- The headroom is reported as peak ÷ paper white, and a player's paper-white override moves UI and highlights together.
- The player's peak setting has a sensible default for Wayland when the preferred description doesn't give one, since `display_hdr_info` is all `None` there. *(From milestone 1, 2026-11-21.)*
- NVIDIA 595 and 610+ are tested separately. PQ on NVIDIA is tried knowing it may get the client disconnected (PQ without metadata does on 610).
- Where HDR isn't possible (X11, no colour management, web), HDR is reported as unavailable, with no platform branches in the runtime.
- The HDR opt-in reaches every surface configuration. `PresentSettings` already goes to the one builder, `create_surface_configuration`, on the first configure and on every resize, but has no fields yet. *(From milestone 2, 2026-11-29.)*
  - When its first field arrives, a unit test shows a non-default setting reaching the configuration.
  - The player's HDR switch changes the settings mid-session. They stay in `WgpuCtx` only, so there's one copy: a setter stores them and sets the pending flag, and the next acquire rebuilds the configuration. `resize` compares whole configurations, so a settings change at the same size still reconfigures.
  - The flag then means a reconfigure is pending, not only a resize, so its doc says so.
- KWin fractional scaling is spot-checked on the AMD machine: the diagnostic cart's border and checkerboards stay exact at a fractional scale factor, as they did at 132.5% on NVIDIA. *(From milestone 2, 2026-11-29: not done when 2b closed, and this milestone runs on that machine anyway.)*
