# Rendering and presentation

**Status:** the framebuffer and the SDR present are built (milestone 2). HDR (B5, with PQ in B6) and tonemapping (B7) aren't built.

## Principles

- **GEEB owns two things:** the virtual framebuffer and the present. Everything else belongs to the cart: passes, order, depth targets, MSAA targets and any compositing. There are no framebuffer layers.
- **Utilities are add-ons** that record into passes the cart owns ([crates.md](../crates.md)).
- **Shaders:** write `@interpolate(flat)` on integer varyings, which naga no longer adds as of wgpu 30.
- **Limits:** the WebGPU defaults, which every target can be relied on to give. Carts can't raise them.
- **Optional features:** `CartConfig::graphics` has a `FeatureSettings`, with a required set and an optional one. A missing required feature is fatal; optional ones are turned on where the adapter has them, and the device says which. Only features WebGPU has can be asked for. The default is texture compression (BC, ETC2 and ASTC), all optional, since every adapter has BC or both of the others ([textures.md](textures.md)). GEEB warns if the device ends up with neither, unless its `expect-compressed-textures` feature is off. Which others are widely available is in [gpu-features.md](../notes/gpu-features.md).
- **The native window** is borderless fullscreen by default, and 1280×720 logical when windowed.

## The framebuffer

- **Two sizings,** chosen by `GraphicsSettings::framebuffer` and changed at runtime with `CartCtx::request_framebuffer_sizing`:
  - **Fixed, 640×360 by default,** integer-scaled and letterboxed. 360 scales evenly to 720p, 1080p, 1440p and 2160p.
  - **Window,** `render_scale` × the surface size, rounded, at least 1 pixel, and clamped with both axes together like the surface. The aspect always matches the window, so it fills the surface with a plain bilinear scale and no letterbox. It's for 3D carts trying resolutions above or below the window's.
- **`Rgba16Float`, display-referred linear light:** 1.0 is paper white, values above it are HDR headroom, and the primaries are BT.709. Wider gamut is reachable as negative components.
  - Colour textures are sampled through sRGB views, and 8-bit sRGB palettes survive `f16` exactly.
  - There's no gamma-space mode: a cart that wants gamma blending uses its own 8-bit target and decodes it.
- **Letterboxing** places the image in whole pixels, at `floor((W − w × s) / 2)`, with black bars.
- **Fixed sizing's sampler:** nearest when magnifying, linear when minifying. With a single mip level, it picks for itself, so windows smaller than the framebuffer get a bilinear downscale with no rebuild. Window sizing samples linear both ways.
- **Scaling is computed in physical pixels,** so fractional desktop scaling and browser zoom stay sharp.
- **The surface clamp:** a window larger than `max_texture_dimension_2d` gets a scaled-down surface, with both axes scaled together.
- **Replacement:** the old texture is destroyed and the generation goes up, so stale views fail loudly. `FramebufferReconfigured` arrives before that run's `tick`. A window resize replaces a window-sized framebuffer, at the next drawn run, and never a fixed one.
- **It lives as long as the device,** so it survives surface loss.

## The present

- **It runs after `draw`, in the same submit,** scaling the framebuffer onto the surface.
- **SDR:** an 8-bit surface with the `Srgb` colour space. The surface's format list decides who encodes: an `*Srgb` format wherever one is offered (native), otherwise the present shader encodes (the web canvas).
- **`PresentTarget`** holds the view format and who encodes, a `PresentEncoding`. That's an exhaustive enum, so a new encoding fails to compile until the present handles it. Only surface configuration creates one.
- **One configuration builder** produces every surface configuration. Resizes apply at the next acquire, so several cost one reconfigure.
- **No overlay.** On web, errors and the "click or press a key to start" gate are DOM elements over the canvas *(not built: errors in B4, the gate in B9)*.
- **Surface results:**
  - `Outdated` reconfigures and retries once.
  - `Timeout` and `Occluded` skip the frame.
  - `Lost` recreates the surface, and a second loss straight after is fatal.
  - `Suboptimal` renders, then reconfigures once (Android landscape returns it every frame).
  - `Validation` is fatal.
  - Surface textures are dropped before the surface is reconfigured or dropped.
- **Device loss is fatal,** reported once. `Destroyed` is swallowed, since GEEB never destroys the device on purpose. Any `device.poll` GEEB adds must be skipped after a fatal error, because polling a lost device panics ([device-loss.md](../notes/device-loss.md)). GEEB doesn't poll yet.
- **Long blocks** in acquire and present are survived, not treated as errors.
- **Frame capture** draws the present again into an sRGB texture, at the surface's size or the framebuffer's, and reads it back without polling the device: natively, later submits complete the map ([loop.md](loop.md), "Frame capture").

## HDR *(not built; B5)*

Platform facts (colour-space order and why, the C table, metadata values, driver versions) are in [hdr.md](../notes/hdr.md). This section is the design.

- **Colour space:** chosen by the present from `format_capabilities`, scRGB first. Carts never see colour spaces.
- **The model is relative to the desktop's white,** so GEEB never needs to know its luminance:
  - C is the reference the encoding declares, and the compositor shows it at the desktop's SDR white. On Wayland C comes from a table by driver and encoding; on Windows it's DXGI's SDR white, in nits.
  - P, paper white, is a ratio to the desktop's white: framebuffer 1.0 lands at P × desktop white. It defaults to 1.0, and the player's calibration moves it.
  - The present writes framebuffer × P × C, divided by 80 for scRGB (where 1.0 means 80 nits), or PQ-encoded.
  - The headroom (peak ÷ paper white) comes from the player's calibration, with a default. On Windows, DXGI's peak can seed the default.
- **Gamut:** the PQ path (B6) converts BT.709 to BT.2020, then clamps at 0, then encodes. scRGB passes negatives through. SDR clamps to [0, 1].
- **Exposed to carts:** the headroom (1.0 on SDR) and the paper-white ratio, everywhere. Absolute nits only where the platform reports them (Windows), so carts work in multiples of paper white.
- **Metadata** is sent through an unsafe crate, from the calibration.
- **Opt-in twice:** the cart enables it, and the player can turn it off. GEEB reports whether it's available and whether it's active.
- **Switching at runtime:** the present settings live in one place (`WgpuCtx`). A setter stores them and marks a reconfigure pending, and the next acquire rebuilds the configuration, so a change at the same size still reconfigures.
- **Build the present pipeline when the surface is configured,** not on the first frame that needs it. The HDR switch changes the present target mid-game, and a pipeline build costs about 5.6 ms (release), a hitch in play.
- **Device creation moves to the wgpu-hal path** behind `request_gpu`, so an unsafe crate can enable `VK_EXT_hdr_metadata`. Keep it open to more extensions: present timing is the likely next one. It also needs a swapchain creation flag and the present call's pNext chain, both built by wgpu-core, so check what the hal path allows.
- **Where:** Linux on Wayland with a compositor that manages colour, and Windows. Reported unavailable elsewhere, with no platform branches in the runtime.

## Tonemapping and exposure *(not built; B7)*

- **An add-on pass, not part of the present.** A 3D cart renders its scene into its own `Rgba16Float` target, tonemaps from there into the framebuffer with an exposure, then draws UI on top, so the UI is never exposed or tonemapped.
- It targets the output headroom, with one function for SDR and HDR. A cart can always write its own pass instead, reading the headroom.
- **The curve:** B7 ships one simple curve, as authored below its knee; the other candidates are compared later on Blackout's lit scene ([tonemapping.md](../notes/tonemapping.md)).
- **Eye adaptation (later):** a compute log-luminance histogram on workgroup atomics (the web has no subgroups), read back asynchronously. The cart turns it into exposure.

## Direct mode *(not built; B7)*

- **Two modes:** composited, through the framebuffer as now, or direct, where the cart writes the surface itself. A cart chooses one in `CartConfig` and can switch at runtime, as with the framebuffer's sizing, with an event before the next `tick`.
- **Why:** a cart that renders into a cheaper target such as `Rgb10a2Unorm`, tonemaps, and then runs output passes such as CMAA2 would otherwise pay an `Rgba16Float` write and an encode pass, and its output passes would see linear float rather than the encoded image.
- **What `draw` gets:** the surface's view with its `PresentTarget`. Its `PresentEncoding` is exhaustive, so a new encoding fails to compile in the cart's own `match`. GEEB skips the present and allocates no framebuffer.
- **The cart takes on** the encoding (a shader encode on web's canvas; scRGB and PQ once HDR lands), scaling, letterboxing and resizes. Add-ons that assume the framebuffer apply only to composited mode.
- **Direct mode requires `COPY_SRC` on the surface,** because frame capture reads the surface itself there. GEEB configures direct surfaces with it, and a surface without it makes a surface capture fail with an error.
  - DX12 always offers it.
  - Vulkan offers it when the driver reports `TRANSFER_SRC`.
  - wgpu 31's web backend reports only `RENDER_ATTACHMENT`, but passes the requested usage to the canvas.
  - **Open:** Android drivers, whether both browsers accept it, and capturing an HDR surface, which isn't sRGB.
