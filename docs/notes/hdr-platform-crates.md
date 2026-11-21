# HDR platform crates: implementation notes

Two `platform/` crates for milestone 4. **Neither is written yet.** These notes record their design, and the wgpu 30.0.2 source facts behind it, from drafts made in chat on 2026-11-21 that aren't in the repo. If code from those drafts ever goes into the repo, it's substantial AI-drafted code for the README's disclosure. The background is in `hdr.md`.

## geeb_vk_hdr

**Purpose:** enables `VK_EXT_hdr_metadata` and sends HDR metadata, which wgpu 30 can't do.

- **`open_device(adapter, desc, strict_webgpu) -> Option<Result<(Device, Queue), OpenDeviceError>>`.** `None` means the adapter isn't Vulkan, so use `request_device` instead.
  - It goes `wgpu::Adapter::as_hal::<Vulkan>()` → `open_with_callback`, adding the extension if `physical_device_capabilities().supports_extension` says so → `create_device_from_hal`. It's synchronous.
  - The callback may only add extensions, never remove them or disable features.
- **`check_descriptor` repeats the checks the hal path skips:** features within the adapter's, the experimental opt-in, strict-WebGPU features and limits.
  - Strict mode rejects non-WebGPU features rather than dropping them, as wgpu does.
  - **On every wgpu bump, diff wgpu-core's `create_device_and_queue` against `create_device_and_queue_from_hal`** (in `wgpu-core/src/instance.rs` in 30.0.2).
- **`HdrMetadata`** holds chromaticities and four luminances. `validate()` rejects non-finite values, chromaticities outside 0..=1, min < 0, max < 1, min ≥ max, MaxCLL or MaxFALL below 1, and MaxFALL above MaxCLL. It provides `BT709_PRIMARIES`, `BT2020_PRIMARIES` and `D65`.
- **`HdrSurface<'window>`** owns the `wgpu::Surface`. Its methods are `configure(&mut self, device, config) -> Result<MetadataStatus, ConfigureError>`, `set_metadata(&mut self, Option<HdrMetadata>)`, and pass-throughs for `get_current_texture`, `get_capabilities`, `display_hdr_info` and `get_configuration`.
- **`MetadataStatus`:** `Sent`, `NoMetadata`, `NotConfigured`, `NotHdr` or `Unsupported`. Splitting `Unsupported` into `ExtensionDisabled` and `NoNativeSwapchain` was suggested but not done.
- **The soundness argument, to keep intact when changing it:**
  - The wrapper owns the surface and is the only thing that configures it.
  - `configured` is set only after error scopes confirm a configure succeeded, so the swapchain always belongs to the loader's device.
  - The stored `wgpu::Device` clone keeps the raw `VkDevice` alive.
  - Metadata is sent only from `&mut self` methods, and only when `color_space.is_hdr()`.
- **Unsafe:** six blocks (three `as_hal`, `open_with_callback`, `create_device_from_hal`, `set_hdr_metadata`).
- **Facts checked in the 30.0.2 source:**
  - `raw_native_swapchain()` is safe, but only reachable through the unsafe `Surface::as_hal`.
  - Vulkan has only the native swapchain implementation.
  - Each configure creates a new `VkSwapchainKHR`.
  - wgpu-hal uses `ash` 0.38, and is re-exported as `wgpu::hal` on native only.
- **Tests:** 19 unit tests, plus one ignored GPU test that opens a real device.

## geeb_wayland_color

**Purpose:** gives S, the display's minimum, peak and gamut on Wayland, plus the C lookup.

- **`ColorFeedback<W: ?Sized>`** (Linux only):
  - `new(Arc<W>)` takes any `W` that has display and window handles and is `Send + Sync`, which `Arc<dyn Window>` satisfies. It returns `Ok(None)` on X11 or without `wp_color_manager_v1`, and does up to 4 blocking roundtrips.
  - `poll()` is non-blocking (`dispatch_pending` then `flush`), and returns `Some(OutputLuminance)` on a new description. There are also `current()` and `last_failure()`.
- **How it works:**
  - It adopts winit's `wl_display` (`Backend::from_foreign_display`) with its own `EventQueue`, and winit's `wl_surface` (`ObjectId::from_ptr`).
  - It binds manager versions 1..=2, handles `preferred_changed`/`preferred_changed2` and `ready`/`ready2`, and calls `get_preferred` then `get_information`.
  - Target luminances win over base ones. A generation counter discards stale descriptions.
- **Rules from sharing winit's connection:**
  - Any protocol error kills winit's connection too, so the crate sends only requests that are always valid.
  - winit reads the socket; `poll` only dispatches what's already been read.
- **Units:** the minimum luminance is ×10000, max and reference are whole cd/m², primaries are ×1 000 000. A `max_cll` or `max_fall` of 0 means unknown.
- **`content_reference(Wsi, Encoding)`** gives `{ nits, basis }`. `Wsi::from_driver_name("NVIDIA")` means proprietary; everything else, NVK included, counts as Mesa. `content_scale(P, S, C) = P × C ÷ S`.
- **Unsafe:** two blocks. **No new crates:** winit-wayland already pulls in `wayland-client` 0.31, `wayland-backend` 0.3 and `wayland-protocols` 0.32 (`staging`).
- **Tests:** 14 unit tests. It hasn't been tested against a real compositor.

## Known gaps in the drafts

1. **`content_reference` is Wayland-only, and silently wrong on Windows,** where C must equal S. Make the output model platform-aware, or give the function a platform input.
2. **Windows S and peak must be polled.** `display_hdr_info()` walks DXGI on every call, so re-query on focus or move, and about once a second. Windows peaks run high, so the player's override matters more there.
3. **Make both crates compile on every target, so GEEB has no `cfg` branches:**
   - On wasm, `open_device` returns `None` and `HdrSurface` is a pass-through with `Unsupported` metadata. It must use plain `configure`, because error scopes can't be polled synchronously on web.
   - `ColorFeedback` gets a stub returning `Ok(None)` on non-Linux targets, Android included.
4. **X11:** S is unknown, so HDR is unavailable, even if the X11 WSI advertises HDR colour spaces.
5. **The C table is hard-coded.** Log `basis` at startup, keep the paper-white override, and add a config or env override for C.
6. **`Unconfirmed` should never happen on native,** but no test configures a real HDR surface. The first diagnostic cart should.
7. **GEEB must drop surface textures** before reconfiguring or dropping `HdrSurface` (#9277).
