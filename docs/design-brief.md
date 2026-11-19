# GEEB design brief

GEEB's working design: the agreed design, scope, the spike plan, open questions and dependency notes. The standing rules live in [`CLAUDE.md`](../CLAUDE.md). Where the two disagree, `CLAUDE.md` wins on rules and the repository wins on what's actually built.

As in `CLAUDE.md`, "I" means me, the engine's author, and "you" means the assistant.

The design below is agreed in principle: it's the default to build on, and when my code deviates from it, we discuss it then and the code wins. Items marked *(proposed)* came from the assistant and aren't agreed yet.

## Design

### Crate boundaries

Split into a separate crate only where that isolates a heavy dependency or a cargo feature. Everything else is a module.

| Crate | Role | Notes |
|---|---|---|
| `crates/geeb` | Runtime and main loop, winit glue (in a `platform` module), re-exports including `geeb::wgpu` | The only crate that depends on winit and `tracing` |
| `crates/geeb_render` | Virtual framebuffer, final present, overlay, wgpu utilities | Takes a `SurfaceTarget`; no winit. Modules: `gpu`, `present`, `resource`, `d2`, `d3`, `text` |
| `crates/geeb_audio` | Kira facade | Never re-exports Kira types |
| `crates/geeb_input` | Key and button enums, the virtual pad and cursor, gamepad backends, bindings | No winit |
| `crates/geeb_assets` | Pure decoders from bytes to CPU data | Uses `wgpu-types` for formats rather than full wgpu, so it stays light enough to fuzz in isolation |
| `platform/*` | Isolated unsafe crates, such as a future `geeb_android_jni` | Omit `forbid(unsafe_code)` |
| `geeb_collide` | Later; wraps parry | Behind a feature |

Features on `geeb`: `audio` (default), `ktx2`, `gltf`, and later `collide` and `ttf`.

### Main loop and the `Cart` trait

```rust
/// The game's entry points, called by the runtime.
pub trait Cart {
    /// Advances the simulation by one fixed step of `dt` seconds.
    fn step(&mut self, ctx: &mut StepContext, dt: f32);

    /// Runs per-frame logic and renders into the virtual framebuffer, for a
    /// frame `dt` seconds long.
    ///
    /// `alpha` is how far the frame lies between the last step and the next,
    /// in `0.0..1.0`, for interpolating rendered state.
    fn frame(&mut self, ctx: &mut FrameContext, dt: f32, alpha: f32);

    /// Handles a lifecycle or text event. Does nothing by default.
    fn event(&mut self, ctx: &mut EventContext, event: &Event) {}
}
```

**Entry:** `geeb::run` takes a `Config` and an init closure, `FnOnce(&mut Context) -> Result<C, E>`. The runtime is generic over the cart (no `Box`, no `dyn`), and holds its lifecycle as an enum swapped with `mem::replace`:

```rust
/// The cart's lifecycle, owned by the runtime.
enum CartState<C, F> {
    /// The GPU isn't ready yet; holds the closure that will create the cart.
    Waiting(F),
    /// The cart has been created and is receiving updates.
    Running(C),
    /// A transitional state used while moving from `Waiting` to `Running`.
    Transitioning,
}
```

**`step` and `frame`:**

- `step` receives the fixed `dt`, so the step rate is configurable. It does no drawing and no frame-dependent work, but can play sounds. Sounds triggered in `step` reach Kira when commands are flushed, once per frame.
- `frame` is always called, including while suspended. The cart always renders into the virtual framebuffer; GEEB skips presenting when there's no surface, and the frame context says whether this frame will be presented.
- `step` keeps running while suspended. A fallback tick (`ControlFlow::WaitUntil`) drives both when there's no surface to request redraws.
- All three contexts can request control actions (exit, fullscreen, cursor grab, window title). The runtime applies them after the callback returns.

**Catch-up and timing:**

- The elapsed time added per frame is clamped. This means the same thing at any step rate, and also covers resuming after a suspend.
- An absolute wall-clock budget caps the time spent stepping per frame, on every platform including web. The budget sits well above web's ~1 ms timer resolution, so no platform branch is needed (spike 2 confirms).
- After dropping time, only the fractional remainder is kept, so `alpha` stays within `0..1`. The accumulator is kept in integer nanoseconds or `Duration`; `dt` is handed out as `f32`.
- **`dt` smoothing**, on every platform:
  - An exponentially weighted moving average (EWMA) of frame intervals estimates the display's refresh period. Intervals far from the estimate (hitches) aren't fed in, and the estimate resets on discontinuities (resume, fullscreen toggles, monitor changes).
  - A frame's raw `dt` is snapped to the nearest whole multiple of the period when it's within a small tolerance, and used raw otherwise (variable refresh displays, dropped frames).
  - The difference between reported and real time is kept as a residual and bled back in, so game time never drifts from wall time.
  - The smoothed `dt` also feeds the step accumulator. When the step rate equals the refresh rate, timer jitter otherwise makes frames alternate between zero and two steps.
  - The EWMA weight and snapping tolerance come from spike 2's measurements.
- The clock is a `cfg`-gated GEEB `Instant`: `std::time::Instant` on native, `performance.now()` through `web-sys` on web.
- On web, `performance.now()` is coarsened (1 ms in Firefox and 100 µs in Chrome without cross-origin isolation, plus jitter; see "Browsers"), and WebGPU has no presentation timing. COOP/COEP headers restore precision; if spike 5 ends up needing them for an AudioWorklet backend, timing improves as a side effect.
- *(proposed: the config fields are `max_frame_time` and `max_step_time`.)*

**Startup sequence:**

1. `can_create_surfaces`: create the window and surface. If the GPU is `Unrequested`, request the adapter then the device (with the surface as `compatible_surface`) as one future, and move to `Pending`.
2. The result always arrives through an `EventLoopProxy` user event, on native too (`pollster` drives it there, `spawn_local` on web).
3. `proxy_wake_up`: the GPU becomes `Ready`. Create the virtual framebuffer, and configure the surface if one exists.
4. In the same handler, cart init runs (`Waiting` becomes `Running`).

If the surface was destroyed while `Pending`, init still runs; the surface is configured on the next `can_create_surfaces`. Before init, the runtime tracks resize and focus state itself, a close request exits directly, and text input is dropped.

```rust
struct Runtime {
    instance: wgpu::Instance,
    window: Option<Arc<Window>>,
    gpu: GpuSlot,
    presentation: Option<Presentation>,
}

enum GpuSlot {
    Unrequested,
    Pending,
    Ready(Gpu),
}
```

The GPU and the surface are separate fields because their lifetimes are independent. The runtime implements winit's `ApplicationHandler` directly; a wrapper that forwards every method by hand fails silently when a forward is wrong or winit adds a method.

**Startup errors** go to `Config::on_start_error: fn(StartError<E>)`. The default prints to the console on each platform, with a specific message when WebGPU isn't available, and on web also shows the error in GEEB's overlay so a failed start isn't a dead canvas. Carts can supply their own hook (write a file, submit a bug report).

```rust
/// An error that stops the runtime before the cart is running.
pub enum StartError<E> {
    /// No suitable GPU adapter or device could be obtained.
    Gpu(GpuError),
    /// The cart's init closure returned an error.
    Init(E),
}
```

**Logging:** GEEB installs its logger with `log::set_logger` and backs off quietly if one is already installed, only setting the max level if its own install succeeded. Carts that want their own logger install it before calling `run`.

### Contexts

| | `StepContext` | `FrameContext` | `EventContext` |
|---|---|---|---|
| Control (exit, fullscreen, cursor grab, title) | ✓ | ✓ | ✓, plus cancelling a close |
| Input | The step view | The frame view | – |
| Audio | ✓ | ✓ | ✓ (e.g. pausing on `Suspended`) |
| Asset loading | ✓ | ✓ | – |
| Save read and write | ✓ | ✓ | ✓ (for `Checkpoint`) |
| GPU device, queue and encoder | – | ✓ | – |
| The virtual framebuffer | – | ✓ | – |
| Whether this frame will be presented | – | ✓ | – |

- Keeping the GPU out of `step` enforces "no frame-dependent work" by construction. Loading from `step` still works, because loaders only produce CPU data; carts upload in `frame`.
- `frame` gets a shared encoder that GEEB submits before its present. Carts can also create and submit their own.

### Events, checkpoints and exit

```rust
/// Something that happened outside the normal step and frame flow.
#[non_exhaustive]
pub enum Event {
    /// The virtual canvas changed size, in canvas pixels. Only sent when the
    /// canvas follows the window; never sent at a fixed resolution.
    Resized { width: u32, height: u32 },
    /// The window gained or lost focus.
    FocusChanged(bool),
    /// Persist anything important now. The process may not continue past
    /// this point, so this is the place to save on every platform.
    Checkpoint(CheckpointReason),
    /// Rendering stopped because the surface went away.
    Suspended,
    /// The surface is back and rendering continues.
    Resumed,
    /// The player asked to close the game. The cart may cancel this.
    CloseRequested,
    /// The game is closing and this can't be cancelled. A checkpoint has
    /// already been sent; use this only to shut things down.
    Exiting(ExitReason),
    /// Text was entered, after keyboard layout and IME processing.
    Text(String),
}

/// Why a checkpoint was sent.
#[non_exhaustive]
pub enum CheckpointReason {
    /// The game is about to be backgrounded and may be killed while there.
    Suspending,
    /// The game is about to exit.
    Exiting,
}

/// Why the game is closing.
#[non_exhaustive]
pub enum ExitReason {
    /// The player closed the window and the close wasn't cancelled.
    WindowClosed,
    /// The operating system sent a termination signal. Reserved: not sent for now.
    Terminated,
    /// The page is being unloaded (web).
    Unloading,
}
```

- One `event` method with an enum keeps delegation simple (a wrapper cart forwards one method), and variants can be added without breaking carts.
- All events are delivered before the frame's steps.
- `Checkpoint` is the single place to save. Carts that save there are correct everywhere without knowing each platform's lifecycle.
- Event order:
  - backgrounding: `Checkpoint(Suspending)`, then `Suspended` where the surface actually goes away
  - window close: `CloseRequested`, then if not cancelled `Checkpoint(Exiting)`, `Exiting(WindowClosed)`
  - page unload (web): `Checkpoint(Exiting)`, `Exiting(Unloading)`

**Where checkpoints come from:**

- **Desktop:** only before an exit GEEB sees, such as a window close. Desktop doesn't suspend, and minimising isn't a suspend. winit 0.31's `exiting` callback is the hook for `Exiting`.
- **Web:** `beforeunload` and `unload` are unreliable, especially on mobile, so `Checkpoint(Suspending)` fires when the page becomes hidden (`visibilitychange`), with `pagehide` as a backstop.
- **Android (later):** the process can't be killed until `onStop` has returned, but winit doesn't expose `onStop`, so the checkpoint goes on winit's `suspended` (`onPause`), which always comes first. It fires more often (e.g. multi-window focus changes); carts can skip a save when nothing changed. Android has no real exit event.

**OS shutdown and signals** aren't handled. On desktop, the OS may end the game without a checkpoint on shutdown, logoff or a termination signal; carts that care should also save at natural points. If this is revisited: Windows terminates a process once it returns from `WM_ENDSESSION`, so a checkpoint would need a window subclass hook (a `platform/` crate) or winit support; Unix needs a handler crate such as `ctrlc` or `signal-hook`.

### Rendering and presentation

- **Utilities, not composition:** GEEB's 2D batcher, text renderer, pre-made shaders and pass helpers record into passes the cart owns (e.g. taking `&mut wgpu::RenderPass<'_>` plus a target description). GEEB never merges its passes with the cart's.
- **Minimal defaults:** a 2D sprite and shape batcher; for 3D, mesh buffer creation, an unlit textured or vertex-coloured shader, and a camera. Everything else goes through raw wgpu.
- **Limits:** start from the WebGPU spec defaults, tuned for mobile Vulkan 1.1 later against vulkan.gpuinfo.org data. Carts can request more through config. *(proposed: if the adapter can't provide them, startup fails with a `StartError::Gpu` naming the limit.)*

**The virtual framebuffer:**

- **Default:** a fixed 640×360, integer-scaled and letterboxed as needed. 360 scales evenly to 720p, 1080p, 1440p and 2160p.
- **Small windows:** below 640×360, GEEB falls back to a bilinear downscale, the only graceful option.
- **Width adaptation (opt-in):** the height stays 360, integer-scaled, and the width follows the window. Intended for games that can handle a variable width, such as most 3D games.
- **Custom resolution:** any size, including one matching the window. Native resolution still renders to a GEEB-owned target (one full-screen copy), keeping a single path.
- `Event::Resized` only fires when the canvas follows the window.
- **Format:** always `Rgba16Float`, in linear light, whatever the surface uses or whether output is HDR, so carts build pipelines once. It blends in linear space, as an sRGB-format target would, so SDR carts look the same. It costs 8 bytes per pixel instead of 4: under 2 MB at 640×360, about 66 MB at native 4K.
- A unit test checks that all 256 8-bit sRGB values round-trip exactly through linear `f16`, which matters for pixel-art palettes.
- **Depth:** GEEB can provide a matching depth target on request, created on first use and resized with the framebuffer.
- It lives as long as the device, so it survives surface loss.

**GEEB draws last:**

- After `frame` returns, GEEB scales the framebuffer onto the surface, then draws its overlay. Queue submissions execute in order, so carts can submit freely during `frame`.
- The overlay holds anything GEEB draws itself: an on-screen keyboard where the platform has none, the rebinding tool, startup errors on web, and later debug overlays.
- With no surface, the present and overlay are skipped.

**HDR output:**

- wgpu (since 30) lets a surface be configured with an explicit colour space (`SurfaceConfiguration::color_space`). The default, `SurfaceColorSpace::Auto`, never picks HDR; `is_hdr()` classifies a colour space, and `Surface::display_hdr_info` reports the display's peak and SDR-white brightness. wgpu doesn't tonemap or gamut-map: whatever is written to the surface must already be encoded for its colour space.
- **GEEB's present does the mapping.** It picks the surface colour space (extended linear scRGB, PQ, or plain sRGB) and encodes the framebuffer for it. Carts never deal with surface colour spaces.
- **Framebuffer convention:** linear light, where 1.0 is SDR reference white ("paper white") and values above 1.0 are highlights. Carts author once; on SDR displays, values above 1.0 are mapped down by the present.
- GEEB exposes the display's headroom (peak ÷ SDR white), so carts can scale highlights and bloom to suit.
- GEEB's overlay renders at SDR white, not peak, so its UI isn't uncomfortably bright. Carts' own UI follows the same convention automatically.
- **HDR is opt-in twice:** the cart enables it in config, and the player can turn it off (many prefer SDR, or have badly calibrated displays). GEEB reports whether HDR is available and whether it's active; the cart's settings decide.
- **Platforms:** Windows (DX12 or Vulkan) through scRGB; Linux only on Wayland, with compositor and driver support; not on web for now (GEEB reports HDR as unavailable there; support is limited anyway, with Chrome's HDR canvas and nothing in Firefox, and it can be added later without affecting carts); Android later, device-dependent.
- How values above 1.0 are mapped (tonemapping) and whether GEEB offers eye adaptation are open question 4.

### Input

- **Players:** any number. GEEB targets single-player games first; multiplayer carts work out their own control schemes on top of the player slots.
- **The virtual pad:** d-pad; A, B, X, Y; two analog sticks; left and right shoulders; left and right triggers (analog, with edges through hysteresis); start and select. No menu or home button (the OS or Steam reserves it) and no gyro. Stick clicks are open question 1.
- **Keyboards** map onto the pad by physical key. Carts prompt with pad button names or glyphs rather than key letters; the rebinding tool stores the logical key label at capture time for display. *(proposed: keyboard-driven sticks are digital, with diagonals normalised to unit length.)*
- **Bindings:** a standard binding format and a rebinding tool (drawn in the overlay). Carts can also rebind internally. *(proposed: bindings persist under `/save/`.)*
- **The virtual cursor:** exactly one, driven by the mouse or by a stick; the mouse never maps onto a stick. Player 1 owns it by default; the cart can hand it to another player (player 2 pauses and opens the inventory) or share it. *(proposed: positions are in canvas pixels, clamped when the real pointer is over the letterbox.)*

  ```rust
  /// Who drives the virtual cursor.
  pub enum CursorOwner {
      /// Only this player's devices move and click the cursor.
      Player(PlayerId),
      /// Every player's devices drive it.
      Shared,
  }
  ```

- **Text** arrives as `Event::Text`. Where the platform has an on-screen keyboard (Android's IME), GEEB requests it; otherwise it can draw one in the overlay.

**Edges and relative input:**

- Button edges are latched per consumer, separately for `step` and `frame`, so neither steals edges from the other and a tap within one interval still registers. Counts let a double tap be seen; they saturate rather than wrap.

  ```rust
  /// The state of one button, as seen by the runtime.
  struct ButtonState {
      /// Whether the button is currently held.
      down: bool,
      /// Edges not yet consumed by a fixed step.
      step_edges: Edges,
      /// Edges not yet consumed by a frame.
      frame_edges: Edges,
  }

  /// Rising and falling edges counted since the last time a consumer looked.
  struct Edges {
      /// The number of presses since the last consume, saturating.
      pressed: u8,
      /// The number of releases since the last consume, saturating.
      released: u8,
  }
  ```

- Relative inputs (pointer motion, scroll) are accumulated per consumer the same way.
- Analog triggers produce edges through a hysteresis threshold at ingestion (e.g. down above 0.6, up below 0.4).
- Sticks default to a 15% radial inner deadzone and a 5% outer deadzone (above 0.95 counts as full), with the output rescaled between them so it ramps from zero. Both are configurable per stick and can be zero. Whether gilrs applies its own deadzone is mine to check.

**Gamepad backends:**

- `GamepadId(u32)`, a positional `Button` enum, and an `Axis` enum with triggers as `0..=1` axes.
- The backend boundary is one `GamepadEvent` enum (`Connected`, `Disconnected`, `Button`, `Axis`); front-end state is derived only from those events.
- gilrs on Windows, Linux and web; winit has no gamepad support.
- Android later: gilrs doesn't support it and winit doesn't expose gamepad events there. Android reports buttons as key events (distinguished by input source) and sticks and triggers as motion events, and can re-emit unhandled gamepad events as keyboard events, so the backend must filter those out of keyboard input. Hotplug may need JNI, in a `platform/` crate.

### Assets and I/O

**Loaded data** (decoded images, mesh data, font atlases) is `Asset<T>`, reference-counted and freed when the last clone drops. GEEB's loaders produce CPU data only; carts upload to the GPU themselves, using GEEB utilities for the common cases (a texture from an image, a mesh buffer set from mesh data).

```rust
/// Loaded data that may still be arriving.
pub struct Asset<T>(Arc<OnceLock<Result<T, AssetError>>>);
```

- Unset means still loading. The main thread sets the value once when it drains the completion queue; after that, reads are lock-free and the state never changes. Set-once rules out hot reloading, which isn't planned.
- `Arc` rather than `Rc`, so carts can send assets to threads of their own.
- No caching by path: loading the same path twice gives two independent assets. Carts can cache if they want.
- *(proposed: a consuming `try_take(self) -> Result<T, Self>`, succeeding only when the asset is ready and this is the last clone, so a cart can upload the data and drop the CPU copy. A `&mut self` version would leave the cell unset, which reads as "loading" to other clones.)*
- *(proposed: an `Event::Loaded` as well as polling.)*

**Loading:**

- Async everywhere: loads return immediately and carts poll the state (loading, ready, failed). There's no async runtime (no tokio, smol or async-fs); the only truly async source is web fetch, driven by the browser through `spawn_local`.
- Sources are a closed enum, resolved once from a virtual path: `Embedded`, `File` (native), `Fetch` (web), and later `Apk`.
- Completions go through a `std::sync::mpsc` queue plus a proxy wake-up, and the frame loop drains it each tick.
- Native loading and decoding can run on another thread. Web has no background threads, so decoding happens on the main thread and can cause hitches. Letting the browser decode PNGs (`createImageBitmap`) is a possible later optimisation.
- Native asset paths resolve relative to `current_exe`, not the working directory.
- **Saving is synchronous** on every platform (`std::fs` on native, `localStorage` with base64 on web, OPFS only if needed), so a save made during a checkpoint completes before the process can be killed.
- **Robustness:** truncated and corrupt files happen, and a panic, a hang, or an allocation sized from a garbage header ends the game, so loaders return clean errors instead. They aren't hardened against deliberately malicious files: GEEB doesn't download content.
- **Rejected crates:** `wgame-fs`, `async_file`, `wasm_lite_std`, `tokio-fs-ext`, `vfs` and `opfs` (too young, pulling in tokio, or lacking APK support).

### VFS

- Every path is absolute and starts with `/save/` or `/data/`. `/data/` is read-only.
- The save directory is the per-user data directory, resolved by hand from XDG and `APPDATA` (no `directories` crate). Failing to find it is a startup error, not a panic.
- **Saves are atomic:** write a temporary file in the same directory, then rename it over the original.
- A case-mismatch diagnostic (with debug logging) catches paths that only work on case-insensitive filesystems.
- On web, `/data/` maps to fetch and `/save/` to `localStorage`.
- **Overlays** let players override installed `/data/` files without modifying or deleting them. Players find ways to mod games anyway; overlays make it non-destructive. Removing an overlay restores the vanilla game, and mods survive updates and store file verification because they never touch the install.
  - They live in the per-user data directory, not the install directory, and are native-only.
  - They're ordered by an `order.txt`, which tolerates CRLF and blank lines and rejects entries that escape the overlay directory (parent, root or prefix components).
  - An unreadable overlay is skipped and logged. A read falls through to the next overlay only when the file isn't found; any other error is reported.
  - One switch (an environment variable or launch flag) disables all overlays, to check the vanilla game or rule mods out of a bug report.
  - Carts can ask which overlays are active, e.g. to mark saves or crash reports as modded.

### Images

- **Formats:** PNG and KTX2. There are explicit load calls per format; a generic load dispatches on the extension or magic bytes.
- **Dimensionality:** the cart states the kind it expects. 1D data requested as 2D is promoted; 2D data requested as 1D is an error. Classification uses the raw KTX2 header before any clamping: `pixelHeight == 0` means 1D and `pixelDepth == 0` means not 3D, so a one-pixel-tall 2D image stays 2D.
- **KTX2 routing** is decided from the header: `VK_FORMAT_UNDEFINED` with a Basis colour model (ETC1S, UASTC) or BasisLZ supercompression goes to `basisu`; everything else goes through the `ktx2` crate. Basis errors are reported as Basis errors.
- **Basis target formats** are chosen from the adapter's supported formats, captured at startup (the loader never needs the device): BC7, then ASTC, then ETC2, then RGBA8, with channel-aware choices (BC5 for two channels, BC4 for one). The uncompressed fallback means loading never fails for want of a compressed format.
- **Regular KTX2** supports Zstd supercompression through `ruzstd`, which `basisu` already brings in.
- **Metadata** uses `wgpu-types` formats. When sRGB is requested, the default view uses the sRGB variant.
- **Upload** uses mip-major data order (`TextureDataOrder::MipMajor`), matching KTX2's layout for arrays and cubes.
- **Validation:** size arithmetic in checked `u64`, data length checked against dimensions, format and mip count, and GEEB's own size caps.

### Meshes

- **Mesh data** is CPU streams for position, normal, tangent (a `vec4` whose `w` gives the handedness), texture coordinates and vertex colours, plus indices.
- **Normalisation on load** (behind the `gltf` feature):
  - Missing normals become flat normals, which needs the mesh unwelded first.
  - Missing tangents, where normals and texture coordinates exist, are generated with MikkTSpace, which the glTF spec asks for and which matches normal maps baked by Blender and most tools. Without texture coordinates, tangents are left out.
  - MikkTSpace may split vertices at tangent seams, so it runs on unwelded triangles and the mesh is re-indexed afterwards.
  - Missing vertex colours become white, so shaders can always read the stream.
  - Normals and tangents are renormalised, with tangent `w` exactly ±1.
- **Tangent generation is also a standalone utility**, so meshes built in code get the same tangents as loaded ones.
- **The GPU mesh buffer set** has one vertex buffer per stream plus an index buffer. The binormal is derived in the shader as `cross(normal, tangent.xyz) * tangent.w`.
- *(proposed: `bevy_mikktspace` 1.0 for MikkTSpace: standalone (no Bevy dependency), safe Rust with no dependencies, byte-identical to the C reference, licensed MIT, Apache-2.0 and Zlib.)*

### Audio

- **Sounds are opaque:** loading returns a `Sound` handle with the same ownership and load-state rules as `Asset<T>`, but samples are never exposed.
- **Voices, buses and emitters** are engine-run instances behind a generational `Handle { index, generation }`. They can end on their own (a one-shot finishing), and a stale generation turns a late call into a harmless no-op.
- **Playing before loaded:** the voice handle exists immediately. When the data arrives, the voice starts at the offset it would have reached had it started on time; if that's past the end, it never plays. This keeps music and ambience in sync. Commands sent before it starts (stop, tweens) are queued. *(proposed: a per-play option to drop a late sound instead, for short effects where a partial start sounds wrong.)*
- **Facade:** `Tween { duration, easing }` for parameter changes. Global effects such as an "underwater" low-pass live on a bus that world sounds are routed through. `mint` is used only internally, to convert glam values for Kira.

### Fonts

- An atlas image plus glyph metrics, generated offline. The runtime only needs PNG decoding and a metrics format.
- Two shaders: plain sampling for bitmap fonts, and a distance-field threshold for SDF/MSDF fonts, which scale and work in 3D.
- Runtime TTF, if ever, is a separate feature-gated crate. Complex text shaping is out of scope.

### Browsers

- **Firefox is the preferred web target.** It's often neglected, so it's tested first, even if that means enabling things in `about:config`. Chrome is tested second.
- **WebGPU in Firefox:** shipped on Windows (141) and Apple Silicon macOS, but not yet enabled by default on Linux in stable as of mid-2026; Nightly has it on. On stable Linux it may need `dom.webgpu.enabled` (and possibly `gfx.webgpu.ignore-blocklist`). Re-check the current state before relying on this. Firefox's WebGPU implementation is built on wgpu, so native and web share much of the same code.
- **Timers:** Firefox clamps `performance.now()` to 1 ms by default (Chrome to 100 µs), much finer when cross-origin isolated. Players using fingerprinting resistance (`privacy.resistFingerprinting`, LibreWolf, Tor Browser) get coarser timers still. Firefox is therefore the worst case for frame timing: if smoothing and the budget hold up there, they hold up everywhere.
- **HDR:** not supported on web for now; GEEB reports it as unavailable in every browser.
- **Audio:** Firefox blocks audible autoplay until a user gesture, the same constraint spike 5 already designs for.

### Entry points

- `geeb` stays a library, and the game crate owns `fn main()`. wasm-bindgen runs a binary's `main` as the start function, so `main` is the same on native and web.
- `geeb`'s run function uses `run_app` on native and `spawn_app` on web.
- Android will need a `cdylib` exporting `android_main`; see `CLAUDE.md`.

### Licensing for shipped games

- A game binary built with GEEB has to include its dependencies' license texts (MIT, Apache-2.0, BSD, Zlib and so on).
- Symphonia is MPL-2.0. Under MPL-2.0 §3.2, distributing it in a binary, even unmodified, requires telling recipients where its source can be obtained; a notice pointing at its published source is enough.
- Before GEEB's first public release, provide an easy way for carts to generate these notices (e.g. `cargo-about`) and document the MPL requirement. This isn't legal advice; re-check before release.

## Scope

The first version stays small.

**Build now:**

- The `Cart` trait, `CartState`, the startup sequence, and `StartError` with the default printer.
- The full `Event` enum, with the checkpoint, close and exit ordering implemented for window close on desktop. Carts write their save logic against these semantics from the start.
- The clamp, the integer accumulator, the wall-clock budget and `dt` smoothing.
- The virtual framebuffer, GEEB-last present, and the overlay as an initially empty pass.
- Per-consumer edge latches and relative-motion accumulation (adding them later would change behaviour carts depend on).
- `Asset<T>`, the generational instance handles, and the async load API, even if native loads are synchronous behind it at first.
- The VFS roots and synchronous, atomic saves.
- GEEB's logger install.

**Shape now, implement later** (the types, variants or config fields exist, so adding the behaviour isn't a breaking change):

- Player slots and the binding table, with hardcoded default bindings until the format is final.
- Configurable GPU limits (only the default is used at first).
- HDR output: the config option and the available/active reporting exist from the start. The present starts SDR-only, and HDR encoding follows once spike 1 has confirmed it on the test machines.
- Web saves, with the `visibilitychange` checkpoint and `Exiting(Unloading)`.

**Later:**

- The rebinding tool UI and the GEEB-drawn on-screen keyboard.
- Step gizmos (retained until the next step so they don't flicker; *proposed:* drawn by a utility the cart calls in `frame`), debug overlays, and custom upscale filters such as a CRT shader.
- Scheduling step-triggered sounds at their simulated-time offset through Kira's clock.
- VFS overlays.
- HDR output on web (Chrome's HDR canvas; Firefox has none yet).
- Android (backend and JNI crate), Opus, TTF, and parry collision.
- License notice generation, before the first public release.

**Not planned:** OS shutdown and signal handling.

## Spike plan

I write the spikes; you advise, review and write unit tests. Spikes are time-boxed, throwaway experiments: what we keep is the answer, not the code.

- One question per spike, numbered in the order I'll do them. Spikes 2 to 5 reuse spike 1's winit and wgpu shell; spike 6 is headless and can run any time.
- They live in `spikes/*` as workspace members (add `"spikes/*"` to `members` when the first one starts), sharing the lockfile and deny config. Anything that goes through the GEEB API belongs in `crates/geeb/examples/` instead.
- Tools: `cargo-deny`, `wasm-bindgen-cli` (exactly matching the `wasm-bindgen` version), binaryen's `wasm-opt`, and `twiggy`.

| # | Spike | Question | Builds on |
|---|---|---|---|
| 1 | Runtime and presentation | Does one code path survive surface loss and async GPU setup, on native and web? | Nothing |
| 2 | Frame timing | Do the clamp, budget and `dt` smoothing give steady motion, given web's coarse timer? | 1 |
| 3 | Lifecycle events | Can each platform produce the checkpoint, close and exit semantics, in order? | 1 |
| 4 | WASM size baseline | What does a minimal web build cost, and which settings shrink it? | 1 |
| 5 | Audio on web | Does Kira work in the browser, and do autoplay rules shape the API? | 1, with 4's baseline |
| 6 | Basis on WASM | Is `basisu` correct, small and robust in the browser? | Nothing |

### Spike 1: runtime and presentation

**Dependencies:** wgpu (no defaults; `std`, `wgsl`, `vulkan`, `dx12`, `webgpu`), winit (exact beta pin), `pollster` (native), and `wasm-bindgen`, `wasm-bindgen-futures` and `web-sys` (web). The `tracing` bridge goes in with winit.

**Done when:**

- It builds and runs on native and web (Firefox first, then Chrome), setting up the web pipeline later spikes reuse (`wasm-bindgen-cli`, a host page, a local server). Record which Firefox version and `about:config` settings WebGPU needed on Linux.
- Startup follows the designed sequence: the GPU result arrives through the proxy on both platforms, and a stand-in for cart init runs only once the GPU is ready.
- A debug key destroys and recreates the surface, both normally and while the device request is still pending (using an artificial delay).
- A texture uploaded before the recreation is drawn again afterwards.
- The virtual framebuffer works: fixed 640×360 with letterboxing, width adaptation, and the bilinear fallback below 640×360. It survives surface recreation.
- A lost or outdated surface is reconfigured, a timeout skips the frame, and a zero-size window is never configured.
- It requests the WebGPU spec default limits and logs the adapter's real limits.

- **HDR:** configure an HDR colour space and draw values above 1.0 on both Linux test machines (Arch with KWin on Wayland, one NVIDIA and one AMD), and on Windows if one is available. On web, check that HDR is reported as unavailable and the SDR path is used. Log `display_hdr_info`.

This feeds the context design and confirms the `Rgba16Float` framebuffer, the optional depth target and the HDR path work in practice.

### Spike 2: frame timing

**Dependencies:** none beyond spike 1.

**Done when:**

- GEEB's `Instant` works on both platforms.
- Raw frame intervals under Fifo are logged on native and web (Firefox and Chrome), at 60 Hz and on a high-refresh display if available, so jitter and the web timer's coarseness show up in real numbers. Firefox's 1 ms timer is the case to tune for; also try it with `privacy.resistFingerprinting` enabled.
- The accumulator runs with the clamp and the budget and logs steps per frame. With the step rate equal to the refresh rate, count how often frames run zero or two steps, with and without smoothing.
- `dt` smoothing is implemented, reported time stays within a small bound of real time over a long run, and the EWMA weight and snapping tolerance are chosen from the measurements.
- The budget works on web without a platform branch.
- After an artificial 200 ms stall, and after the tab has been hidden for a while, the clamp takes effect and the period estimate isn't thrown off.
- Something visibly moves (a scrolling square), so stutter can be judged by eye as well as in numbers.

### Spike 3: lifecycle events

**Dependencies:** none beyond spike 1.

**Done when:**

- On desktop, closing the window produces `CloseRequested`, which can be cancelled; if it isn't, `Checkpoint(Exiting)` then `Exiting(WindowClosed)` follow, in logged order.
- On web, hiding the page and `pagehide` produce checkpoints, in Firefox and Chrome. Test a tab switch, a tab close, and backgrounding a mobile browser if a phone is to hand. A `localStorage` write made in the checkpoint survives.
- An atomic save is never left corrupted when the process is killed mid-write (`kill -9` in a loop).

### Spike 4: WASM size baseline

**Dependencies:** none beyond spike 1.

**Done when:**

- A size table compares `opt-level` `s` and `z`, fat and thin LTO, and `wasm-opt -Os` and `-Oz`, each raw, gzipped and brotli-compressed.
- `twiggy top` shows where the space goes.
- The effect of `log`'s `release_max_level_warn` and of nightly `panic_immediate_abort` is measured (measure only; don't adopt).
- The chosen settings and baseline are recorded in this brief, so later work can report its size cost against it.

### Spike 5: audio on web

**Dependencies:** kira (no defaults; `cpal`, `ogg`, `vorbis`), which pulls in cpal, Symphonia, glam, mint and `pastey` (a proc macro). Linux needs the alsa-lib headers. It reuses spike 1's shell for the user gesture browsers require before audio.

**Done when:**

- Audio plays after the first click. Find out whether the manager can be created before the gesture and resumed, or must be deferred; if deferred, GEEB has to queue commands until audio is ready.
- A bus with a low-pass filter, a tweened parameter, and a moving spatial emitter with a listener all work on web, in Firefox and Chrome.
- Sounds load from in-memory bytes.
- A sound played before its data arrives starts at the right offset, or not at all if it would already have finished.
- The frame-stall threshold for dropouts is measured (e.g. a 50 ms hitch every N frames).
- The size increase over spike 4's baseline is recorded.

**Decision point:** if cpal's main-thread web backend drops out badly, the alternative is an AudioWorklet backend. That needs WASM threads, meaning nightly `-Zbuild-std` plus COOP/COEP headers. That's my decision; don't adopt it silently.

### Spike 6: Basis on WASM

**Dependencies:** `basisu` (exact pin; no defaults; `std`, `zstd`, pulling in `ruzstd`). Dev-only: `wasm-bindgen-test`.

**Done when:**

- WASM output is byte-for-byte identical to native golden files. The corpus is generated with the upstream basisu CLI or `toktx`, and covers ETC1S and UASTC, with and without Zstd, with mipmaps, and with sizes that aren't multiples of 4. Targets: RGBA32, BC7, ETC2, ASTC 4x4.
- Size is measured for RGBA32 only against all formats, to see whether LTO strips unused transcoders.
- The amount of `unsafe` in `basisu` is counted.
- A `cargo-fuzz` target (bytes, then parse, then transcode the smallest mip to RGBA32) has run for some hours, looking for panics, huge allocations from declared dimensions, and hangs. It lives in `fuzz/`, excluded from the workspace, and runs with `cargo +nightly fuzz`. Run Miri on tiny images if unsafe code is found.

GPU upload waits until spike 1 is done.

## Still to evaluate

Check the current state of each option before recommending it.

- **Collision:** parry is the likely choice, for colliders and queries only (shape casts, including nonlinear time-of-impact). My background is 2D SAT and CCD, plus acceleration structures.
  - My 2D CCD approach raycasts against the Minkowski sum implicitly: cast against each shape placed at the other's vertices and keep the minimum entry and maximum exit, which is exact in 2D. In 3D, edge-edge faces of the Minkowski sum aren't produced by vertex placement, which is what GJK/EPA handles through support functions. I'll be learning GJK, so explain it from the foundations when we get there.
  - Parry uses glam through `glamx`. The last `glamx` checked (0.1.3) depended on glam 0.30, while Kira pins 0.34. Check `cargo tree -d` when parry goes in. If they differ: a conversion layer, two glam copies for a while, or an upstream bump in `glamx`.

## Open design questions

1. **Stick clicks and the keyboard map:** with L3 and R3, the pad needs 24 keyboard bindings. Options: drop stick clicks; keep them on the pad but unbound on the keyboard by default (bindable, and carts are told not to put essential actions there); or bind everything. The default keyboard map isn't drafted yet.
2. **Virtual cursor details:** which stick drives it, and whether the cart can choose; which button clicks when a stick drives it; and whether that stick still reports as stick input.
3. **Device-to-player assignment:** whether every connected device drives player 1 by default (so a single-player game works with whichever controller is picked up), with carts opting into one device per player for multiplayer.
4. **Tonemapping and eye adaptation:** what GEEB's present does with values above the display's range, and what GEEB offers beyond that.
   - The default mapping: a plain clamp (SDR carts look exactly as they do now; HDR output passes values through up to peak), or a curve.
   - Which tonemappers, if any, GEEB provides (e.g. ACES, AgX, Khronos PBR Neutral), and whether as present options or as utilities carts run themselves. Curves designed for SDR compress everything into 0 to 1, so HDR output needs variants parameterised by the display's peak.
   - Eye adaptation (auto-exposure) needs the scene's luminance, usually from a compute pass such as a histogram, so it's game-specific. It may fit better as a utility than as part of the present.

## Dependency notes

A snapshot from 2026-11-18 and 2026-11-19. Versions move, so re-verify before relying on any of this.

**Pins:**

- **winit `=0.31.0-beta.4`:** betas break their API from one to the next. Backends are split into `winit-*` crates, and `raw-window-handle` 0.6 is always on (no `rwh_06` feature).
- **basisu `=0.1.0`:** one release (2026-07-18), one commit, a solo maintainer. No required dependencies; parses `.ktx2` itself; claims byte-exact conformance with the C++ reference; not fuzzed upstream.
- **pollster `=1.0.1`:** 1.0.2 (2026-11-17) is too new to trust yet. Relax to `"1.0"` once it has aged.
- **wasm-bindgen `=0.2.130`:** `wasm-bindgen-cli` must match exactly. The wasm-bindgen crates release together.

**Feature gotchas:**

- **gltf 1.4.1:** the default `import` feature pulls in `image`, which `deny.toml` bans. Use no defaults, plus `utils` and `names`. `gltf-json` brings in serde and serde_json derives.
- **kira 0.12.6:** defaults include `cpal-realtime-dbus`. Hard-depends on glam 0.34 and mint. `cpal` is an implicit feature. Symphonia, its decoder, has no Opus support.
- **gilrs 0.11.2:** with no defaults, it needs `wgi` or `xinput` on Windows. Linux probably needs the libudev headers.
- **ktx2:** maintained; used for the regular (non-Basis) KTX2 path, since `basisu` only parses Basis files.
- **wgpu 30.0.2:** defaults include `gles` and `metal`, neither wanted. wgpu logs through `log`. Surface colour space selection (HDR output) arrived in 30.0.0.
- **winit:** logs through `tracing` with default features off, so there's no proc macro; hence the `log` bridge in `geeb`.
- **bevy_mikktspace 1.0.0:** requires Rust 1.85.1. docs.rs failed to build 1.0.0, so read the source or the last successful build's docs.

**Cargo 1.100 lints:** `[lints.cargo]` is stable (2026-11-12), with `unused_dependencies`, `unused_workspace_dependencies` (no per-dependency exemption), `missing_lints_inheritance` and `unused_workspace_package_fields` at `warn` by default. The `tracing` bridge needs `use tracing as _;` (not yet verified to satisfy the lint), and platform-only dependencies go in target-specific tables.

**CI:** `actions/checkout` v7.0.1 is pinned by SHA `3d3c42e5aac5ba805825da76410c181273ba90b1`, which came via a summariser; verify it against the upstream tag.
