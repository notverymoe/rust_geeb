# HDR

**Checked:** 2026-11-21, against the wgpu and wgpu-hal 30.0.2 sources. **For:** B8, and B11 for PQ. The design is in [rendering.md](../design/rendering.md).

## Platforms

- **Native is Vulkan only,** so one metadata path covers Windows and Linux.
- **Wayland:** `color-management-v1` (wayland-protocols 1.41+, staging). Mesa 25.1+ (RADV, ANV) implements it in the WSI. NVIDIA open modules 595.58.03+ ship `VK_EXT_swapchain_colorspace` and `VK_EXT_hdr_metadata`; 580 offers only sRGB. KWin has had HDR since 6.0. `VK_hdr_layer` isn't needed.
- **X11, web, Android:** HDR is unavailable.

## Choosing a colour space

From `format_capabilities` only, and **never `PASS_THROUGH_EXT`**: Mesa lists it for every format, and it comes out washed out.

1. `Rgba16Float` × `ExtendedSrgbLinear`.
2. `Rgb10a2Unorm` (or BGRA) × `Bt2100Pq`, PQ-encoded by the present. Not on NVIDIA (see below).
3. `Srgb`.

- Log `format_capabilities` on every start.
- If the OS toggles HDR mid-run, query again and reconfigure.

## C and calibration

- **On Wayland, the compositor shows the content reference C at the desktop's SDR white,** whatever that white is. So framebuffer 1.0 written as C lands on desktop white without GEEB knowing its luminance.
- **C on Wayland:** Mesa scRGB is 80 (the protocol default), NVIDIA scRGB is 203 (it declares Windows-style `(0, 80, 203)`), and PQ is 203 on any driver. Without C, the same value is 2.5× dimmer on NVIDIA.
- **C can't be read back,** so it's a table by driver and encoding. Log where it came from, and allow an override.
- **The peak isn't known on Linux,** so the headroom comes from the player's calibration. On Windows, `display_hdr_info()` gives the SDR white (C) and the peak, through DXGI; poll it about once a second, since it walks DXGI on every call.
- **Dropped (2026-12-02): the compositor's preferred image description,** read through an unsafe crate on winit's Wayland connection. It would give the desktop's white, the peak and the gamut live, following KWin's brightness slider. But any protocol error from it kills winit's connection too, and players expect to calibrate HDR anyway.
- **First test:** a framebuffer 1.0 patch next to the desktop's white on both GPUs at the default calibration. With PQ, a saturated patch beside it catches a missing BT.709 → BT.2020 matrix.

## Metadata

- **Without `VK_EXT_hdr_metadata`,** NVIDIA scRGB clips above 1.0 and Mesa gets no headroom. wgpu 30 has no API for it, so an unsafe crate sends it through wgpu-hal. Upstreaming it would let that crate go.
- **Send** after every configure (each makes a new swapchain) and whenever the calibration changes.
- **Values on Wayland are in content units:** max and MaxCLL = headroom × P × C; min 0; MaxFALL nonzero and at most MaxCLL; primaries BT.709 (scRGB) or BT.2020 (PQ), with D65. On Windows it's plain nits, and optional.
- **Validate first** (all finite, min < max, max ≥ 1, MaxCLL and MaxFALL ≥ 1, MaxFALL ≤ MaxCLL). Invalid metadata gets the client disconnected on NVIDIA.
- **PQ on NVIDIA is unsafe:** 610.43.x sends zeroed metadata when the app sends none, and KWin disconnects the client.

## The unsafe crate (not written)

- **Device and metadata:**
  - `open_device` goes through `as_hal::<Vulkan>()`, then `open_with_callback` (only adding the extension if supported), then `create_device_from_hal`. It returns `None` off Vulkan. It must repeat the checks the hal path skips (features, limits, strict WebGPU), so diff wgpu-core's `create_device_and_queue` against `…_from_hal` on every bump.
  - `HdrSurface` owns the surface and is the only thing that configures it. Metadata goes only from `&mut self`, and only for HDR colour spaces.
  - About six unsafe blocks.
- **It must compile on every target,** so GEEB has no `cfg` branches: on wasm, plain `configure` and `Unsupported` metadata.
- **X11** means HDR is unavailable.

## Drivers

- **NVIDIA 615.78.08** (the dev machine) fixes the KWin HDR crashes, and HDR content played fine (2026-12-02). The crushed blacks reported on 610+ are unconfirmed.
- **NVIDIA 595** had a "dark colours" regression on KDE Wayland even with HDR off.

## Test matrix

| GPU | Surface | Check |
|---|---|---|
| RADV (Mesa 26.2) | scRGB, KWin HDR on and off | 1.0 is desktop white; headroom only once metadata is sent |
| RADV | PQ (B11, forced) | 1.0 matches desktop white; the saturated patch isn't oversaturated |
| NVIDIA 615.78.08 | scRGB, on and off | no clipping with metadata; no dark colours in SDR |
| NVIDIA | PQ without metadata | expect a disconnect |
| Both | SDR | matches XWayland; never PassThrough |
| Both | toggle HDR, move between outputs | new metadata or a reconfigure; no crash on `Suboptimal` |

Check what's sent: `WAYLAND_DEBUG=client 2>&1 | grep -E 'set_luminances|set_mastering|set_max_c'`.

## Open

- Does wgpu plan Wayland `display_hdr_info`, or a metadata API?
- Does the white patch confirm C = 203 on NVIDIA and 80 on Mesa?
- Does a MaxFALL of 0 get rejected?
- Which colour spaces do the Windows Vulkan drivers offer?
