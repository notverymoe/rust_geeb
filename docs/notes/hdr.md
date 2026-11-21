# HDR output (milestone 4)

Researched 2026-11-21, with the wgpu and wgpu-hal 30.0.2 sources read directly. The brief's HDR section holds the agreed design. The planned `platform/` crates are described in `hdr-platform-crates.md`.

## Platform state

- **Native is Vulkan only** (decided 2026-11-21). One metadata path covers Windows and Linux. Windows machines with no usable Vulkan driver lose GEEB. The DXGI part of the `windows` crate stays in the build, because wgpu-hal reads Windows HDR display info through it.
- **Wayland:**
  - `color-management-v1` (wayland-protocols 1.41+, still in staging as far as could be checked).
  - **Mesa 25.1+** (RADV, ANV) implements it in the common WSI, and offers HDR colour spaces when the compositor advertises it.
  - **NVIDIA 595.58.03+** (nvidia-open) ships `VK_EXT_swapchain_colorspace` and `VK_EXT_hdr_metadata`. 580 offers only sRGB on KDE Wayland. The closed-module flavour is unverified.
  - **KWin** has had HDR since Plasma 6.0, a "Windows HDR apps" setting since 6.6, and is currently on 6.8.
  - `VK_hdr_layer` isn't needed.
- **X11, web, Android:** HDR is reported as unavailable.

## Choosing the colour space

Choose from `format_capabilities` only, and **never `PASS_THROUGH_EXT`**. Mesa lists PassThrough for every format, so a naive "last match" picks it, and the image shows unmanaged and washed out.

1. HDR requested and `Rgba16Float` × `ExtendedSrgbLinear` offered: use it. It's linear, and matches the framebuffer directly.
2. Otherwise `Rgb10a2Unorm` (or the BGRA variant) × `Bt2100Pq`, with the present PQ-encoding. **Not on NVIDIA:** see below.
3. Otherwise SDR with `Srgb`.

Log `format_capabilities` on every start. It's the most useful thing in a bug report. If the OS toggles HDR mid-run, query the capabilities again and reconfigure.

## Luminance

- **The model (P, S, C):**
  - P is paper white: framebuffer 1.0, the desktop's SDR white by default, or the player's override.
  - S is the desktop's SDR white. In GEEB, S and P are the same unless the player overrides P.
  - C is the content reference the swapchain's encoding declares.
  - Headroom is peak ÷ P.
  - On Wayland, content nits = fb × P × C ÷ S. On Windows, scRGB and PQ are absolute, so C = S.
- **Where the values come from:**
  - On Linux, `display_hdr_info` is all `None`, so S, the peak and the gamut come from the Wayland preferred image description, through `geeb_wayland_color`.
  - KWin folds the user's calibration and brightness into those values, and updates them live as the HDR brightness slider moves.
  - The player's setting stays as the override.
- **The C values:**
  - Mesa scRGB: 80, the protocol default, so scRGB 1.0 shows at desktop white.
  - NVIDIA scRGB: 203. NVIDIA declares `(0, 80, 203)`, the Windows convention. The protocol's own note on Windows scRGB agrees.
  - PQ, any driver: 203.
  - The same framebuffer value is therefore about 2.5× dimmer on NVIDIA than on Mesa unless C is applied. **Test this first:** draw a framebuffer 1.0 patch next to the desktop's white on both machines.

## HDR metadata

- **Why it's needed:**
  - Without `VK_EXT_hdr_metadata`, NVIDIA scRGB clips everything above 1.0 (KWin takes 80 nits as the content maximum), and Mesa scRGB gets no headroom.
  - wgpu 30 has no metadata API, so a `platform/` crate goes through wgpu-hal (option (a)).
  - Upstreaming it to wgpu is worth doing in parallel, so the crate can be deleted later.
- **When:** re-send after every configure (each configure creates a new swapchain), and whenever S changes. A change in S doesn't need a reconfigure.
- **Values, in content units on Wayland** (display nits × C ÷ S):
  - max luminance and MaxCLL = peak × C ÷ S;
  - min = min × C ÷ S, or 0;
  - MaxFALL is nonzero and at most MaxCLL, for example C;
  - primaries are the display's target primaries, otherwise BT.709 for scRGB and BT.2020 for PQ, with a D65 white point.
  - On Windows, metadata is in plain display nits, and is optional: Microsoft doesn't recommend sending it.
- **Validate before sending:** min < max, every value finite, max ≥ 1, MaxCLL and MaxFALL ≥ 1. Invalid metadata gets the client disconnected on NVIDIA.
- **PQ on NVIDIA is unsafe:** 610.43.x sends zeroed mastering metadata when the app sends none, and KWin (and reportedly wlroots) then disconnects the client, possibly before GEEB's first metadata lands. Prefer scRGB on NVIDIA.

## Driver hazards

- **NVIDIA 595 had a "dark colours" regression on KDE Wayland even with HDR off** (Blender #155467). Check GEEB's SDR path on 595.
- **NVIDIA 610+:** crushed blacks with KWin HDR on, and KWin crashes on HDR game launch. Test 595 first, and treat 610+ as separate rows in the matrix.

## Test matrix

| GPU and driver | Surface | KWin HDR | Check |
|---|---|---|---|
| AMD RADV, Mesa 26.2.x | scRGB F16 | on and off | 1.0 is desktop white; highlights above 1.0 only once metadata is sent |
| AMD RADV | PQ 10-bit | on | 203-nit white matches the desktop; the brightness slider moves both |
| NVIDIA 595 (open), and 610+ as separate rows; 580 as a negative control | scRGB F16 | on and off | no clipping above 1.0 with metadata; no dark colours in SDR |
| NVIDIA | PQ, without metadata | on | expect a disconnect, confirming the hazard |
| Both | SDR sRGB | on and off | matches XWayland; PassThrough is never chosen |
| Both | toggle HDR at runtime, and move the window between HDR and SDR outputs | – | `preferred_changed` leads to new metadata or a reconfigure; no crash on `Suboptimal` |

On both GPUs, check what each driver sends with `WAYLAND_DEBUG=client 2>&1 | grep -E 'set_luminances|set_mastering|set_max_c'`.

## Open

- Does wgpu plan to fill `display_hdr_info` from Wayland, or add an HDR metadata API?
- Does the white patch confirm C = 203 on NVIDIA and 80 on Mesa?
- Does NVIDIA 615+ still send zeroed metadata for PQ?
- Does the protocol or KWin reject a MaxFALL of 0?
- Which colour spaces do the Windows Vulkan drivers advertise for `Rgba16Float`?
