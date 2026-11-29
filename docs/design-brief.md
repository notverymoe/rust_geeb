# GEEB design brief

GEEB's working design: the agreed design, scope, the milestone table and open questions. The standing rules live in [`CLAUDE.md`](../CLAUDE.md). Each milestone's plan and decisions are in `docs/milestones/`, research outcomes and dependency notes are in `docs/notes/`, and [`index.md`](index.md) maps them. Where the two disagree, `CLAUDE.md` wins on rules and the repository wins on what's actually built. This brief is frozen apart from milestone findings: change it only to record what a milestone settled, or when I ask.

As in `CLAUDE.md`, "I" means me, the engine's author, and "you" means the assistant.

The design below is agreed in principle: it's the default to build on, and when my code deviates from it, we discuss it then and the code wins. Items marked *(proposed)* came from the assistant and aren't agreed yet.

## Design

### Crate boundaries

Split into a separate crate only where that isolates a heavy dependency or a cargo feature. Everything else is a module.

| Crate | Role | Notes |
|---|---|---|
| `crates/geeb` | Runtime and main loop, winit glue (in a `platform` module), the load-job executor, re-exports including `geeb::wgpu` and `geeb::time` | The only crate that depends on winit and `tracing` |
| `crates/geeb_wgpu` | GPU setup (instance, adapter, device and surface), the virtual framebuffer (`Framebuffer`) and the present pass (`Presenter`) | No winit. HDR work (milestone 4) is mostly here, with its cart-facing settings in `geeb` |
| `crates/geeb_draw` *(proposed name)* | Rendering utilities: the 2D batcher, text, pre-made shaders, mesh buffers, texture upload, the tonemap pass, eye adaptation | Records into passes the cart owns. Depends on wgpu and `geeb_assets` types, not on the runtime, so it's usable on its own |
| `crates/geeb_audio` | Kira facade | Never re-exports Kira types |
| `crates/geeb_input` | Key and button enums, the virtual pad (and later the cursor), gamepad backends, bindings | No winit |
| `crates/geeb_assets` | Pure decoders from bytes to CPU data | Uses `wgpu-types` for formats rather than full wgpu, so it stays light enough to fuzz in isolation |
| `platform/*` | Isolated unsafe crates: `geeb_vk_hdr` (HDR metadata through wgpu-hal) and `geeb_wayland_color` (the compositor's luminances), planned for milestone 4 and not written yet, and a future `geeb_android_jni` | Omit `forbid(unsafe_code)` |
| `geeb_collide` | Later; wraps parry | Behind a feature |

Features on `geeb`: `audio` and `draw` (both default), `ktx2`, `gltf`, and later `collide` and `ttf`.

### Main loop and the `Cart` trait

```rust
/// The game's entry points, called by the runtime.
pub trait Cart: Sized {
    /// Describes the cart: its config, and the init closure that creates it
    /// once the GPU is ready.
    fn prepare() -> PreparedCart<Self>;

    /// Advances the game by `dt`. Runs whether or not anything is drawn.
    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration);

    /// Renders the current state into the virtual framebuffer. Only runs once
    /// a surface texture has been acquired, and never advances the game.
    fn draw(&mut self, ctx: &mut CartCtx<'_>);

    /// Handles a lifecycle event. Does nothing by default.
    fn event(&mut self, ctx: &mut CartCtx<'_>, event: CartEvent) {}
}
```

The code has the exact signatures; this shows the shape.

**Entry:** the game crate writes `geeb_main!(MyCart)`, a `macro_rules!` macro that writes `main` and starts GEEB with `MyCart::prepare()`. The init closure is boxed, `FnOnce(&mut CartCtx<'_>) -> Result<MyCart, Box<dyn Error>>`, and runs once the GPU is ready. `main` returns `()` on both platforms; a native-only exit code isn't pursued. The runtime is generic over the cart, and holds its lifecycle as an enum swapped with `mem::replace`: `CartState::NotReady` (holding the init closure), `Running` (holding the cart), and a failed state.

**Ticks and frames:**

- `tick` holds game logic and always runs. `draw` renders from the state `tick` left, and can run without a `tick` before it (after a fallback tick, or at recovery), so it must not advance the game.
- There's no engine-level fixed step: one `tick` per redraw or fallback tick, with a variable `dt`, as in Love2D. Determinism isn't a goal (no replays or lockstep networking).
- **A redraw acquires first.** It acquires the surface texture, then runs `tick` and `draw`. If acquiring fails (no surface, a timeout, an occluded window), nothing runs: a timeout requests another redraw straight away, and otherwise the fallback tick keeps the game going until redraws resume.
- **The fallback tick** (`ControlFlow::WaitUntil`) runs `tick` whenever redraws don't arrive: with no surface, and also while a surface exists but redraws have stopped (`requestAnimationFrame` pauses in hidden tabs, and Wayland stops frame callbacks for minimised windows). It's due `max_dt` after the last run of any kind, not the last tick, so it can't land just after a draw-only run. It sets `undrawn_tick`, and the next redraw that acquires skips its `tick` while the flag is set, then clears it, so no run ticks twice for one drawn frame.
- **Ticks are at least `min_dt` apart.** A redraw less than `min_dt` (a `Duration` in `CartConfig`, default 1 ms) after the last tick only draws. The skipped time isn't lost, because the next tick's `dt` is measured from the last tick and covers it. This handles displays above 1 kHz, back-to-back runs, and coarse browser clocks (Firefox's 1 ms, or `privacy.resistFingerprinting`) without inventing game time; the cost is a repeated frame when a run coalesces. Zero is allowed, and then `dt` can be zero.
- **Background ticks are intended:** game logic keeps running with no surface, in hidden tabs and in minimised windows. Browsers throttle hidden pages' timers to about once a second (measured in milestone 1: 1 s in Chrome, 0.5 to 1 s in Firefox), so ticks there are slow rather than stopped, and the `dt` clamp applies.
- **Uploads can happen in any callback** (init, `event`, `tick` or `draw`). Queue submissions execute in order, so a write made in `tick` is in place before the `draw` that uses it.
- **GEEB submits at the appropriate points:** usually right after each callback, though the event callbacks delivered together may share one submit after the last of them. A submit is empty if nothing was recorded, and skipped once a fatal error has been reported. `write_buffer` and `write_texture` hold their staging memory until the next submit, and GEEB can't see whether a cart wrote anything, so submitting after every callback (or batch of events) stops staging piling up during tick-only stretches. `draw`'s submit carries GEEB's present pass, then the present.
- Callbacks can request control actions (exit, fullscreen, cursor grab, window title, each as it's added). The runtime applies them after the callback returns.
- **Fixed steps are the cart's business.** Carts that want one (Tetris-style logic, physics) run their own accumulator inside `tick`, and physics substeps are up to them. They should read input once per tick, outside the step loop, and feed it into the steps; otherwise every substep sees the same press. A small fixed-step accumulator utility comes later, once a cart shows the need.

**`dt` bounds and smoothing:**

- `dt` lies between `min_dt` and `max_dt` (both `Duration`s in `CartConfig`, defaults 1 ms and 50 ms; `max_dt` is raised to `min_dt` if it's smaller). The lower bound holds by construction (see "Ticks and frames"), and time beyond `max_dt` is dropped, so a single long block, a hitch or a throttled hidden tab moves nothing further in one tick than the clamp allows. That bounds misbehaviour, but doesn't remove frame-rate dependence: integration error still varies with `dt` (a jump can be slightly higher at 144 Hz than at 60 Hz), and carts that care use exact formulas or substep.
- **Game time keeps up with the wall clock down to `1 / max_dt`** (20 fps by default). Below that, every redraw follows a fallback tick and only draws, so every tick is a clamped fallback tick and the game runs slow (about 75% speed at 15 fps). That's accepted: games are expected to run at 30 fps or more, and sub-20 fps is unplayable anyway. If it turns out to be common, a larger default `max_dt` lowers the threshold (about 66 ms for 15 fps, 100 ms for 10 fps), at the cost of larger `dt`s.
- Time is tracked, and `dt` handed out, as `Duration`.
- `geeb::time` re-exports `Instant` and `Duration`: `std::time` on native, `web_time` on web (already in the tree through winit).
- On web, `performance.now()` is coarsened (1 ms in Firefox and 100 µs in Chrome without cross-origin isolation, plus jitter; see "Browsers"), and WebGPU has no presentation timing. COOP/COEP headers restore precision; if milestone 10 ends up needing them for an AudioWorklet backend, timing improves as a side effect.
- **`dt` smoothing** is designed from milestone 3's measurements. It matters more without a fixed step, since timer jitter shows up directly as stutter. The direction: an exponentially weighted moving average (EWMA) of frame intervals estimates the refresh period, ignoring hitches and resetting on discontinuities; raw `dt` is snapped to a whole multiple of that period when within tolerance; and a residual keeps total game time tracking wall time.

**Startup sequence:**

1. `can_create_surfaces`: create the window and surface. If the GPU hasn't been requested, request the adapter then the device (with the surface as `compatible_surface`) as one future. Device creation sits behind one function (`request_gpu`), which calls `request_device` for now. From milestone 4, native opens the device through `geeb_vk_hdr`'s hal path instead, which enables HDR metadata where supported and repeats `request_device`'s validation; it's synchronous, so it runs inside the same future and the sequence doesn't change.
2. The result always arrives through an `EventLoopProxy` user event, on native too (`pollster` drives it there, `spawn_local` on web).
3. `proxy_wake_up`: the GPU is ready. Create the virtual framebuffer, and configure the surface if one exists.
4. In the same handler, cart init runs (`NotReady` becomes `Running`).

If the surface was destroyed while the request was pending, init still runs; the surface is configured on the next `can_create_surfaces`. Before init, the runtime tracks resize and focus state itself, a close request exits directly, and input is ignored. The GPU and the surface are held separately, because their lifetimes are independent. The runtime implements winit's `ApplicationHandler` directly; a wrapper that forwards every method by hand fails silently when a forward is wrong or winit adds a method.

**Fatal errors** (startup and later) go to the cart's `CartReport`, which receives the error as `&dyn Display`. Without one, GEEB prints to the console on every platform. On web it also shows the message in a default DOM element, so a failed start is never a black page (whether that element also appears alongside a cart's own report is still open). Every uncaptured wgpu error is fatal (fatal-on-first), and the first fatal error wins. Software adapters are accepted. On web, the first uncaptured error always arrives (Firefox deduplicates later ones by message; Chrome sends every one), and `device.lost` is the reliable signal for everything after it. Messages that name the fix (the Firefox prefs, a driver update) come later.

**Logging:** GEEB installs its logger with `log::set_logger` and backs off quietly if one is already installed, only setting the max level if its own install succeeded. Carts that want their own logger install it before GEEB starts.

### The cart context

One `CartCtx<'a>` serves every callback (init, `event`, `tick` and `draw`). It holds only what exists so far; each subsystem joins with the milestone that builds it.

| In `CartCtx` | From |
|---|---|
| GPU device and queue, an encoder, the virtual framebuffer, control requests | Milestone 1 |
| Save read and write | Milestone 7 (with `event`) |
| Starting load jobs | Milestone 9 |
| Audio | Milestone 10 |
| Input | The gamepad tester |

- Fields are borrowed, and getters return `&'a`, so a cart can hold the device and the framebuffer while the encoder is borrowed.
- Each callback gets its own encoder, created before it runs whether or not the cart uses it, and submitted by GEEB after the callback, or after the batch of events (see "Ticks and frames"). Carts can also create and submit their own.
- The framebuffer is owned by the runtime's cart engine and lent to the context.
- A method whose meaning depends on the callback says so in a "Meaningful in:" doc line, rather than through types. Rejected: a phase type parameter, `Deref` wrappers per callback, and capability traits; all add API weight for little safety.

### Events, checkpoints and exit

`CartEvent` is passed by value. Its one variant so far is `FramebufferReconfigured`, from milestone 2; milestone 7 adds the rest below. How a cart cancels `CloseRequested` is decided there.

```rust
/// Something that happened outside the normal tick flow.
#[non_exhaustive]
pub enum CartEvent {
    /// The framebuffer was replaced, so anything built from its old view
    /// has to be rebuilt. Sent before that run's `tick`; never for the first
    /// framebuffer, or for a window resize alone.
    FramebufferReconfigured,
    /// The window gained or lost focus.
    FocusChanged(bool),
    /// Persist anything important now. The process may not continue past
    /// this point, so this is the place to save on every platform.
    Checkpoint(CheckpointReason),
    /// Rendering stopped because the surface went away.
    Suspended,
    /// The surface is back and rendering continues.
    Resumed,
    /// The player asked to close the game. The cart may cancel this
    /// (how is decided in milestone 7).
    CloseRequested,
    /// The game is closing and this can't be cancelled. A checkpoint has
    /// already been sent; use this only to shut things down.
    Exiting(ExitReason),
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
- All events are delivered before the next `tick`.
- `Checkpoint` is the single place to save. Carts that save there are correct everywhere without knowing each platform's lifecycle.
- Event order:
  - backgrounding: `Checkpoint(Suspending)`, then `Suspended` where the surface actually goes away (on Android an earlier checkpoint can come first; see below)
  - window close: `CloseRequested`, then if not cancelled `Checkpoint(Exiting)`, `Exiting(WindowClosed)`
  - page unload (web): `Checkpoint(Exiting)`, `Exiting(Unloading)`

**Where checkpoints come from:**

- **Desktop:** only before an exit GEEB sees, such as a window close. Desktop doesn't suspend, and minimising isn't a suspend. winit 0.31 has no exit callback, so after an uncancelled `CloseRequested` GEEB sends `Checkpoint(Exiting)` and `Exiting(WindowClosed)` itself, then calls `exit()`. The runtime's `Drop`, which runs when the loop ends, is the backstop.
- **Web:** `beforeunload` and `unload` are unreliable, especially on mobile, so `Checkpoint(Suspending)` fires when the page becomes hidden, with `pagehide` as a backstop. GEEB reads `document.hidden` from its own `visibilitychange` listener: winit's `Occluded(true)` also fires when the canvas scrolls out of view, so it doesn't mean the page was hidden. A `pagehide` into the bfcache arrives as winit's `suspended()`; any other `pagehide` makes winit exit and drop the runtime, so `Checkpoint(Exiting)` and `Exiting(Unloading)` are sent from the runtime's `Drop`.
- **Android (later):** the process can't be killed until `onStop` has returned. winit's `suspended` is `onStop`; `onPause` isn't exposed. android-activity most likely releases Java's `onStop` once the native side has picked the event up, not once it's handled, so a save started in `suspended` isn't guaranteed to finish before the process becomes killable. GEEB therefore checkpoints twice: early, on the first of focus loss (`Focused(false)`) or `destroy_surfaces`, and again on `suspended`. Focus loss also fires for multi-window changes and system dialogs, so it triggers a checkpoint but never `Suspended`. Carts skip a save when nothing changed, and saves stay small and fast. Milestone 6 measures when saves finish against `onStop`; until then the docs only promise that a save starts before `onStop` returns. Android has no real exit event, and winit drops `SaveState` and `Destroy`. System Back (the button or gesture) produces `CloseRequested` (see "Input" for how it arrives): the cart can cancel it (to open a pause menu, say), and otherwise GEEB finishes the activity through the usual checkpoint and exit order.

**OS shutdown and signals** aren't handled. On desktop, the OS may end the game without a checkpoint on shutdown, logoff or a termination signal; carts that care should also save at natural points. If this is revisited: Windows terminates a process once it returns from `WM_ENDSESSION`, so a checkpoint would need a window subclass hook (a `platform/` crate) or winit support; Unix needs a handler crate such as `ctrlc` or `signal-hook`.

### Rendering and presentation

- **Utilities, not composition:** GEEB's 2D batcher, text renderer, pre-made shaders and pass helpers live in their own crate (`geeb_draw`) and record into passes the cart owns (e.g. taking `&mut wgpu::RenderPass<'_>` plus a target description). GEEB never merges its passes with the cart's.
- **Minimal defaults:** a 2D sprite and shape batcher; for 3D, mesh buffer creation, an unlit textured or vertex-coloured shader, and a camera. Everything else goes through raw wgpu.
- **The native window** is borderless fullscreen by default, and 1280×720 logical when windowed.
- **Built-in shaders** write `@interpolate(flat)` on integer varyings (naga stopped defaulting it in wgpu 30) and never pass textures as function parameters (a Mali driver crash). *(proposed: debug builds create the instance with `STRICT_WEBGPU_COMPLIANCE`, so native development can't rely on features the web lacks.)*
- **Limits:** start from the WebGPU spec defaults, tuned for mobile Vulkan 1.1 later against vulkan.gpuinfo.org data. Carts can request more through config. *(proposed: if the adapter can't provide them, startup fails with a fatal error naming the limit.)*

**The virtual framebuffer:**

- **Default:** a fixed 640×360, integer-scaled and letterboxed as needed. 360 scales evenly to 720p, 1080p, 1440p and 2160p.
- **Letterboxing:** the image is placed in whole pixels, at offsets `floor((W - w × s) / 2)`, so an odd pixel goes to the right or bottom bar. The bars are black.
- **Small windows:** below 640×360, GEEB falls back to a bilinear downscale, the only graceful option. One sampler covers both paths: the framebuffer has a single mip level, so magnifying samples nearest and minifying samples linear, with no flag and no pipeline rebuild on resize.
- **Fractional scaling:** integer scaling is computed in physical pixels, so fractional desktop scaling and browser zoom don't blur or shimmer pixel art. On web, the canvas's backing size has to match device pixels exactly.
- **The surface clamp:** a window larger than the device's `max_texture_dimension_2d` gets a surface scaled down to fit, with both axes scaled together. On web the browser stretches the backing store to the canvas, so clamping the axes separately would distort the image.
- **Sizing modes** beyond fixed 640×360 are deferred (`milestones/later-decisions.md`, D14), which aims for something more generic than the two below.
- **Width adaptation (opt-in):** the height stays 360, integer-scaled, and the width follows the window. Intended for games that can handle a variable width, such as most 3D games.
- **Custom resolution:** any size, including one matching the window. Native resolution still renders to a GEEB-owned target (one full-screen copy), keeping a single path.
- **Replacement:** a replaced framebuffer's texture is destroyed and the generation goes up, so a stale view fails loudly. The cart gets `CartEvent::FramebufferReconfigured` before that run's `tick`. Resizing the window only reconfigures the surface, so it never sends that.
- **Format:** always `Rgba16Float`, in linear light, whatever the surface uses or whether output is HDR, so carts build pipelines once. It blends in linear space, as an sRGB-format target would, so SDR carts look the same. It costs 8 bytes per pixel instead of 4: under 2 MB at 640×360, about 66 MB at native 4K.
- **Palettes survive exactly:** storing linear light as `f16` shifts an encoded 8-bit sRGB value by at most 0.08 of a step, well under the 0.5 that would change it, so pixel-art palettes come out as authored. This comes from theory, confirmed by a one-off script, so there's no unit test; the milestone 2a screenshots check the GPU side.
- **Encoding:** always linear light. Carts sample colour textures through sRGB views, so they always shade, blend and filter in linear light. There's no gamma-space mode: a cart that wants gamma-space blending (the Aseprite and Love2D look) renders into its own 8-bit target through non-sRGB views, and decodes that into the framebuffer itself.
- **Depth:** GEEB provides no depth target. Carts create their own at the framebuffer's size (a helper is `later-decisions.md`, D12).
- It lives as long as the device, so it survives surface loss.

**GEEB draws last:**

- After `draw` returns, GEEB scales the framebuffer onto the surface, in the same submit. Queue submissions execute in order, so carts can submit freely during `draw`.
- **SDR output:** the surface is 8-bit RGBA or BGRA with `SurfaceColorSpace::Srgb`. The surface's format list decides who encodes, not the platform: an `*Srgb` format wherever one is offered, so the hardware encodes (desktop Vulkan, most Android surfaces), and otherwise a plain unorm format, so the present shader encodes, with the exact inverse of the hardware's decode (the web canvas). There are no `view_formats` until Firefox's canvas support is confirmed (`later-decisions.md`, D15).
- **The present target:** `PresentTarget` holds the view format and who encodes, as an exhaustive enum, so milestone 4's encodings fail to compile in the present until they're handled. Only surface configuration creates one, and each `Frame` carries it. The presenter rebuilds its pipeline when the target changes, and its bind group when the framebuffer's generation does. Carts never see it.
- **One configuration builder:** every surface configuration, the first and every resize, comes from one function, built from the surface's formats, the device's `max_texture_dimension_2d`, the size and the cart's present settings. A resize is applied at the start of the next acquire, so several resizes between two frames cost one reconfigure, and none if the rebuilt configuration is unchanged.
- **There's no overlay:** the present is the last pass. On web, startup and fatal errors, and the "click or press a key to start" gate, are DOM elements over the canvas, because a failure doesn't close the page. On native and Android a fatal error ends the process. Developer-only debug text may come later; nothing GEEB draws is for players.
- With no surface, nothing is acquired, so `draw` and the present are skipped.
- **Surface results:** every `get_current_texture` result is handled. `Outdated` reconfigures and retries once; `Timeout` and `Occluded` skip the frame; `Lost` recreates the surface, and a second loss straight after recreating it is fatal; `Suboptimal` renders, then reconfigures once before the next acquire, and further `Suboptimal` frames are presented as they are until the next resize. That's for Android, where landscape returns it every frame (wgpu doesn't pre-rotate). A real `Validation` result is fatal: wgpu 30 reports it through the uncaptured-error handler, and an error scope can't catch it on web, where `pop_error_scope` resolves asynchronously. Surface textures are dropped before the surface is reconfigured or dropped (wgpu #9277).
- **Device loss is fatal.** `set_device_lost_callback` is registered, and a lost device produces one fatal report (milestone 5 tests this). `Destroyed` is swallowed: GEEB never calls `destroy()` on purpose, and dropping the device never fires the callback, so an exit can't produce a device-lost report.
- Acquire and present can block for a long time (Wayland with the window hidden, on older stacks), so the loop should treat a long block as a stall rather than a frame interval (milestone 3 settles the policy).

**HDR output:**

- wgpu (since 30) lets a surface be configured with an explicit colour space (`SurfaceConfiguration::color_space`). The default, `SurfaceColorSpace::Auto`, never picks HDR; `is_hdr()` classifies a colour space, and `format_capabilities` lists the colour spaces each format supports. `Surface::display_hdr_info` reports absolute luminances only on Windows (through DXGI); on Linux every field is `None`. wgpu doesn't tonemap, gamut-map or send HDR metadata: whatever is written to the surface must already be encoded for its colour space.
- **GEEB's present does the mapping.** It picks the surface colour space from `format_capabilities`: `Rgba16Float` with extended linear scRGB first, then a 10-bit format with PQ, then plain sRGB. It never picks `PassThrough`, which Mesa offers for every format and which comes out unmanaged (grey on an HDR desktop). On NVIDIA, scRGB is strongly preferred, because PQ without metadata can get the client disconnected. Carts never deal with surface colour spaces.
- **Framebuffer convention:** display-referred linear light, where 1.0 is paper white and values above 1.0 are HDR headroom. Anything that needs compressing into the display's range, such as a 3D scene's lighting, is tonemapped by the cart before it reaches the framebuffer (see below). The present only encodes, clipping what the display can't show (everything above 1.0 on SDR).

**The luminance model (P, S, C):**

- **P, paper white:** the luminance framebuffer 1.0 maps to, where SDR content and UI land. It's a value in nits: the desktop's SDR white by default, or the player's override, as HDR games expose it.
- **S, SDR white:** the desktop's SDR white. In GEEB, SDR white and paper white are the same quantity; they only differ when the player overrides P.
- **C, content reference:** the reference white the swapchain's encoding declares. The compositor shows content at C where the desktop shows S.
- **The present** writes content nits = framebuffer × P × C ÷ S, then divides by 80 for scRGB or PQ-encodes (÷ 10000). With no override (P = S), framebuffer 1.0 lands at the desktop's white.
- **Where S and C come from:**

  | Platform | S | C |
  |---|---|---|
  | Wayland (KWin) | The compositor's preferred image description for the surface, through `geeb_wayland_color`; it follows the brightness slider and monitor changes | scRGB on Mesa: 80 (the protocol default, so scRGB 1.0 is desktop white). scRGB on NVIDIA: 203 (it declares Windows-style scRGB, 1.0 = 80 nits). PQ: 203 |
  | Windows | `display_hdr_info`'s `sdr_white_nits` (DXGI), polled at a low rate rather than every frame, since it moves with the SDR brightness slider | Equal to S, because scRGB and PQ are absolute there |

- **C can't be observed:** the Vulkan driver attaches its own image description, which GEEB's connection can't read back. It's looked up by driver and encoding, logged at startup with where the value comes from, and can be overridden for testing. Milestone 4's white-patch test confirms each value.
- **Absolute authoring:** GEEB exposes `paper_white_nits` and `peak_nits`. Carts that think in nits write `nits / paper_white_nits`, so a 1000-nit highlight lands at 1000 nits on every HDR platform while UI stays at the player's paper white.
- **Headroom:** GEEB exposes the output headroom, peak ÷ P (1.0 when output is SDR), so tonemap passes and carts can scale highlights and bloom to suit. Raising paper white leaves less headroom. The peak comes from the platform where it's reported (optimistic on Windows, where it's EDID-sourced), and a player setting overrides it or stands in where it isn't reported.
- **HDR metadata:** GEEB sends HDR10 static metadata after every surface configure, through `geeb_vk_hdr`. Without it, NVIDIA on KWin clips everything above scRGB 1.0 and Mesa gives no headroom. On Wayland the values are in content units (display nits × C ÷ S); on Windows they're plain nits and matter less, since Microsoft advises against relying on them. Metadata is validated before sending: an invalid value (minimum not below maximum, say) gets the client disconnected on NVIDIA.
- UI drawn at framebuffer 1.0 lands at paper white, not peak, so it isn't uncomfortably bright.
- **HDR is opt-in twice:** the cart enables it in config, and the player can turn it off (many prefer SDR, or have badly calibrated displays). GEEB reports whether HDR is available and whether it's active; the cart's settings decide.
- **Platforms:** Windows and Linux, through Vulkan. On Linux, only on Wayland with compositor colour management and driver support (Mesa 25.1+, NVIDIA 595.58.03+ with the open modules). Where S is unknown (X11, or a compositor without colour management), HDR is reported as unavailable rather than enabled blind. Not on web for now (GEEB reports HDR as unavailable there; support is limited anyway, with Chrome's HDR canvas and nothing in Firefox, and it can be added later without affecting carts). Android later, device-dependent, with its own source for S and C.

**Tonemapping and exposure:**

- Tonemapping, if GEEB provides it, is a utility pass in `geeb_draw`, not part of the present. A 3D cart renders its scene into its own `Rgba16Float` target (about 1.8 MB at 640×360), runs the tonemap pass from there into the framebuffer with an exposure, then draws its UI on top. 2D carts skip it, and their colours land as authored.
- Doing it in the present would expose and tonemap the UI along with the scene (a HUD that brightens in dark rooms). Fixing that there would need a second UI layer composited by the present, which is more API than one utility call.
- Exposure is a parameter of the pass, set by the cart each frame.
- **The curve is undecided, and the utility isn't a requirement.** The candidates and their tradeoffs are in [later-decisions.md](milestones/later-decisions.md) (D16). Whichever ships targets the output headroom, with one function for SDR and HDR. If it isn't built when a cart first needs it, it's rescheduled, and that cart runs its own pass. *(Changed 2026-11-27.)*
- **Custom tonemappers** need no plug-in API: the cart writes its own pass in place of the utility, reading the headroom.
- **Eye adaptation** is a utility too: GEEB measures and the cart decides. A compute pass builds a log-luminance histogram of the scene target and reads it back asynchronously; arriving a frame or two late doesn't matter at adaptation speeds. The cart turns it into exposure with its own policy (speed, clamps, compensation, metering range). A histogram can meter on a percentile range, ignoring the brightest and darkest bins, which a mip-chain average can't. Compute shaders are available on every target, since there's no WebGL2 path.

### Input

- **Players:** any number. GEEB targets single-player games first; multiplayer carts work out their own control schemes on top of the player slots.
- **The virtual pad:** d-pad; A, B, X, Y; two analog sticks, which click (L3 and R3); left and right shoulders; left and right triggers (analog, with edges through hysteresis); start and select. No menu or home button (the OS or Steam reserves it) and no gyro.
- **A pad, not a keyboard:** GEEB's model assumes a pad, and carts prompt with pad button names or glyphs rather than key letters. The keyboard is second class: it maps onto the pad by physical key and covers only the part without sticks (see "Keyboard" below).
- **Bindings:** a standard binding format, with hardcoded defaults at first. A rebinding tool comes later; it would store the logical key label at capture time, for display. Carts can also rebind internally. *(proposed: bindings persist under `/save/`.)*
- **No mouse or virtual cursor for now.** A mouse option may come later, though it would take the right hand off the keyboard map. The cursor design for later: exactly one cursor, driven by the mouse or a stick (the mouse never maps onto a stick), owned by player 1 by default, and handed to another player or shared by the cart (`CursorOwner::Player(id)` or `CursorOwner::Shared`).
- **No text input for now.** Games that need text entry implement it themselves. `CartEvent::Text` and an on-screen keyboard can be added later without breaking carts.
- **Android** *(later)* requires a gamepad, with no on-screen controls for now. With no pad connected, the player needs telling and a way out. System Back is the way out (see "Events"); who shows the message is part of open question 1. winit delivers Back as a `BrowserBack` key on older targets, and with targetSdk 36 (which Google Play requires) predictive back stops it being sent at all. GEEB ships the manifest opt-out (`android:enableOnBackInvokedCallback="false"`) at bring-up, then registers an `OnBackInvokedCallback` through JNI in a `platform/` crate before Google removes the opt-out. Either becomes `CloseRequested`.

**Keyboard:**

- It covers the d-pad, face buttons, shoulders, triggers, start and select. Sticks and stick clicks need a pad. So the keyboard suits 2D carts, and 3D carts that limit themselves to that subset, as PS1 games did with d-pad tank controls before analog sticks. Other 3D carts need a gamepad.
- The default map, by physical key. It's hardcoded for now, and the defaults can change later.

  | Pad | Keys |
  |---|---|
  | D-pad | W, A, S, D |
  | A (south), B (east), X (west), Y (north) | K, L, J, I |
  | Left trigger, left shoulder | Q, E |
  | Right shoulder, right trigger | U, O |
  | Start, select | Enter, Backspace *(proposed)* |

- Each hand owns its side of the pad, as on a real pad, so two-handed combos (aim on the left trigger, fire on the right) stay two-handed. The shoulders sit on the index-finger keys and the triggers on the outer ones.
- Escape isn't bound: browsers use it to leave fullscreen and release pointer lock, so carts can't count on seeing it.
- **Opposing directions:** a keyboard can hold left and right together, which a d-pad can't. The keyboard backend resolves them last-input-wins, so carts never see a d-pad state a real pad can't produce.

**Edges and relative input:**

- Button edges are counted since the previous tick, so a tap that starts and ends between two ticks still registers, and a double tap can be seen. Counts saturate rather than wrap. "Pressed" means "since the previous tick" everywhere, including the docs.

  ```rust
  /// The state of one button, as seen by the runtime.
  struct ButtonState {
      /// Whether the button is currently held.
      down: bool,
      /// The number of presses since the previous tick, saturating.
      pressed: u8,
      /// The number of releases since the previous tick, saturating.
      released: u8,
  }
  ```

- Where several keys or devices drive one button (every device on player 1, say), `down` is held while any source holds it, and the counts come from transitions of that combined state. Pressing a second source while the first is held isn't a second press.
- When the mouse arrives, relative inputs (motion, scroll) will accumulate per tick the same way.
- Analog triggers produce edges through a hysteresis threshold at ingestion (e.g. down above 0.6, up below 0.4).
- Sticks default to a 15% radial inner deadzone and a 5% outer deadzone (above 0.95 counts as full), with the output rescaled between them so it ramps from zero. Both are configurable per stick and can be zero. Whether gilrs applies its own deadzone is mine to check.

**Gamepad backends:**

- `GamepadId(u32)`, a positional `Button` enum, and an `Axis` enum with triggers as `0..=1` axes.
- The backend boundary is one `GamepadEvent` enum (`Connected`, `Disconnected`, `Button`, `Axis`); front-end state is derived only from those events.
- gilrs on Windows, Linux and web; winit has no gamepad support. On the web, Firefox gives pads that miss its evdev heuristic `mapping = ""`, with indices that differ from Chrome's. *(proposed: if the gamepad tester shows gilrs's web backend handling this badly, replace it there with a small direct `web-sys` backend.)*
- **Triggers:** pads without an SDL mapping row report triggers as axes (`LeftZ`/`RightZ`), others as analog buttons, so a trigger's value is the larger of the two sources, and GEEB's own threshold gives the digital state.
- Android later: gilrs doesn't support it. winit delivers pad buttons as key events (the d-pad as arrow keys, face buttons as unidentified keys) and already marks every key event handled, so B can't fall through to the system's Back. But winit drains android-activity's input queue itself and turns motion events only into pointer events, so stick and trigger axes are lost. The backend therefore needs a `platform/` crate with a small Java or Kotlin shim that hooks `onGenericMotionEvent` and forwards the axes over JNI (GameActivity's Paddleboat is the alternative). Hotplug may need JNI too.

### Assets and I/O

Loading runs as **load jobs**: async Rust, where the compiler turns each job into a state machine and GEEB's small executor drives it. Only jobs ever `.await`; the cart's callbacks stay synchronous, so the async surface is a handful of functions.

```rust
/// Starts a load job. `f` runs once, and its future runs on a worker thread
/// (native) or between frames (web).
fn load<T, F, Fut>(ctx: &mut CartCtx<'_>, f: F) -> Job<T>
where
    T: Send + 'static,
    F: FnOnce(Loader) -> Fut,
    Fut: Future<Output = Result<T, LoadError>> + Send + 'static;

/// Reads one file from `/data/`.
async fn read(loader: &Loader, path: &str) -> Result<Vec<u8>, IoError>;

/// Reads several files at once, returning them in request order.
async fn read_many(loader: &Loader, paths: &[&str]) -> Vec<Result<Vec<u8>, IoError>>;

/// Lets the frame (web) or other jobs (native) run before continuing.
async fn yield_now(loader: &Loader);

/// A running load job. Dropping it cancels the job at its next await.
pub struct Job<T> { /* ... */ }
```

**Jobs:**

- A job reads files through its `Loader`, decodes them with `geeb_assets`'s pure decoders, and returns whatever the cart wants: one image, a model with its textures, a whole level. The cart checks the `Job` in `tick` and takes the result once it's ready. A job that wants to deliver partial results sends them over its own channel.
- **Dependencies are ordinary code.** A glTF loader is an `async fn` that reads the `.gltf`, then the buffers and images it names; a level loader awaits several of those. *(proposed: a path-resolve helper on `Loader`, since glTF URIs are relative to the `.gltf` file. Embedded `data:` URIs and GLB files need no further reads.)*
- **Errors:** `?` works throughout, and a failure lands on the `Job`.
- **Cancellation:** dropping the `Job` drops the future wherever it's paused. Destructors run, and outstanding reads cancel their requests. Work already running between awaits finishes first.
- **Order:** a job's own steps happen in program order, except where the code deliberately runs things concurrently. `read_many` covers concurrent reads; GEEB ships a small `join_all` for running sub-loaders concurrently, so carts don't need the `futures` crate.
- **When results appear:** whenever they're ready. On native, jobs run on worker threads, so a `Job`, or anything a job shares through its own `Arc` or channel, can change at any point, including mid-frame. On web, jobs only run between frames. GEEB doesn't latch results at frame boundaries: it can't latch state a job shares on its own, and determinism isn't a goal. Native is therefore the stricter environment for timing assumptions, which suits testing on desktop.
- **Never wait for a job inside a callback.** Carts check jobs and return control to GEEB; they never spin or block until a result appears. On native a busy-wait only stalls the frame, because the worker carries on; on web it hangs the page, because the job can't make progress while the frame runs. GEEB can't detect or prevent this, for the same side-channel reason, so its docs have to carry the guidance. (The `Send` bound does rule out one related deadlock: a `MutexGuard` isn't `Send`, so a job can't hold a lock across an `.await`.)
- **No caching by path:** reading the same path twice reads it twice. Carts can cache if they want.
- **The boot job:** `Config` can hold one job that runs before init, overlapping the GPU request; init receives its result directly. It's meant for a small boot set (loading-screen art, fonts, title music), not a whole game.
- **GPU upload** happens in any of the cart's callbacks, from the job's CPU data, with GEEB utilities for the common cases (a texture from an image, a mesh buffer set from mesh data).
- *(proposed: progress on `Job`, from the reads GEEB sees. Totals can grow as a job discovers dependencies, so loading bars shouldn't assume a fixed total.)*
- *(proposed: a panic in a job aborts the game, matching web, where `panic = "abort"` already applies.)*

**Soundness and friction:**

- `'static + Send` means a job can't hold borrows of cart or engine state across frames, and `Loader` is an owned handle rather than global context. Borrows inside a job (`&Loader` passed into a sub-loader) live in the job's own pinned state.
- **The `Send` pitfall:** holding a non-`Send` value (an `Rc`, a `RefCell` borrow) across an `.await` makes the whole job non-`Send`, and the compiler error points at the await. This is the main friction left for cart authors, and GEEB's docs need a short section on it.

**The executor:**

- Tasks are boxed `Send` futures. Wakers are built with `std::task::Wake` on an `Arc`, which is safe code, so `forbid(unsafe_code)` holds. There's no async runtime (no tokio, smol or async-fs).
- **Two drivers behind one boundary:** a small worker pool on native; on web, the main loop polls ready jobs between frames, within a time budget. The `Send` bound applies on web too, so the API is identical everywhere.
- Reads are GEEB's own leaf futures. Sources are a closed enum, resolved once from a virtual path: `Embedded`, `File` (native), `Fetch` (web), and later `Apk`.
- On web, JS objects such as a fetch's `JsFuture` aren't `Send`, so they can't live inside jobs. Each fetch runs as a separate local task (`spawn_local`) that fills a slot and wakes the job.
- Native asset paths resolve relative to `current_exe`, not the working directory.

**Loading on web:**

- Web has no background threads, and code between awaits runs without a break, so every decode is a main-thread hitch of its full length. Each await gives the frame back, so a loading screen keeps animating, stuttering once per large decode.
- **Carts planning a web release should load up front:** in the boot job, and at level transitions behind a loading screen, not during play. Structure loading code so the bulk of it happens at those boundaries.
- Milestone 9 and the load thrasher measure what a decode actually costs on web, so this guidance can give a concrete rule of thumb (for example, the cost of a 1024² PNG in Firefox).
- `yield_now` only helps loops the cart writes itself; GEEB's decoders are synchronous.
- Escape hatches, only if a real cart proves them necessary: decoding in a web worker (a second wasm instance, passing buffers back), or letting the browser decode PNGs (`createImageBitmap`).

**Saving and robustness:**

- **Saving is synchronous** on every platform (`std::fs` on native, `localStorage` with base64 on web), so a save made during a checkpoint completes before the process can be killed. Android is the exception to the guarantee; see "Where checkpoints come from".
- **Web saves:** `localStorage` has a small per-origin quota, base64 adds a third to every save, and hosts that serve every game from one origin share the quota. GEEB's per-cart cap is settled in milestone 7. A failed write (`QuotaExceededError`, or storage blocked in a sandboxed iframe) reaches the cart as a save error, never silently. Saves stay atomic there too: write a temporary key, then the real one, so a failed write can't destroy the last good save.
- Private windows don't keep web saves, and an embedded build (in an itch.io iframe, say) doesn't share saves with a standalone one, because browsers partition storage by top-level site.
- OPFS isn't used for checkpoints: its synchronous writes only exist in workers, and nothing guarantees an asynchronous write finishes during `pagehide`.
- **Robustness:** truncated and corrupt files happen, and a panic, a hang, or an allocation sized from a garbage header ends the game, so loaders return clean errors instead. They aren't hardened against deliberately malicious files: GEEB doesn't download content.
- **Rejected crates:** `wgame-fs`, `async_file`, `wasm_lite_std`, `tokio-fs-ext`, `vfs` and `opfs` (too young, pulling in tokio, or lacking APK support).

### VFS

- Every path is absolute and starts with `/save/` or `/data/`. `/data/` is read-only.
- The save directory is the per-user data directory, resolved by hand from XDG and `APPDATA` (no `directories` crate). Failing to find it is a startup error, not a panic.
- **Saves are atomic:** write a temporary file in the same directory, then rename it over the original.
- A case-mismatch diagnostic (with debug logging) catches paths that only work on case-insensitive filesystems.
- On web, `/data/` maps to fetch and `/save/` to `localStorage`.
- **Overlays (later)** let players override installed `/data/` files without modifying or deleting them. Players find ways to mod games anyway; overlays make it non-destructive. Removing an overlay restores the vanilla game, and mods survive updates and store file verification because they never touch the install.
  - They live in the per-user data directory, not the install directory, and are native-only.
  - They're ordered by an `order.txt`, which tolerates CRLF and blank lines and rejects entries that escape the overlay directory (parent, root or prefix components).
  - An unreadable overlay is skipped and logged. A read falls through to the next overlay only when the file isn't found; any other error is reported.
  - One switch (an environment variable or launch flag) disables all overlays, to check the vanilla game or rule mods out of a bug report.
  - Carts can ask which overlays are active, e.g. to mark saves or crash reports as modded.

### Images

- **Formats:** PNG first. KTX2 with Basis Universal follows when a cart needs larger textures: game assets are large, and compressed textures go a long way on every platform. The rest of this section is the KTX2 design. There are explicit decode functions per format; a generic one dispatches on the magic bytes.
- **Dimensionality:** the cart states the kind it expects. 1D data requested as 2D is promoted; 2D data requested as 1D is an error. Classification uses the raw KTX2 header before any clamping: `pixelHeight == 0` means 1D and `pixelDepth == 0` means not 3D, so a one-pixel-tall 2D image stays 2D.
- **KTX2 routing** is decided from the header: `VK_FORMAT_UNDEFINED` with a Basis colour model (ETC1S, UASTC) or BasisLZ supercompression goes to `basisu`; everything else goes through the `ktx2` crate. Basis errors are reported as Basis errors.
- **Basis target formats** (decided 2026-11-21) are chosen from the adapter's supported formats, captured at startup (the loader never needs the device). Device creation requests every compressed-texture feature the adapter offers. There's no fixed attempt order: the order below is only a preference among the families the adapter actually supports, and in practice it rarely decides anything. Desktop adapters, native and web, expose BC alone, so they get BC7. Android adapters, native and web, expose ASTC and ETC2 but rarely BC, so they get ASTC. Only adapters that expose both BC and ASTC (Adreno 7xx and later, some ChromeOS and Intel configurations) reach the tie-break.
  - The default preference is BC7, then ASTC 4x4, then ETC2, then RGBA8, with channel-aware choices (BC5 for two channels, BC4 for one).
  - *(proposed: a tie-break by source format. UASTC prefers ASTC 4x4, because it was designed to map almost directly onto it, which makes that transcode the cheapest and closest to lossless. ETC1S keeps the default preference. Whether ETC1S gains anything from BC7 over ETC2 is unchecked.)*
  - The uncompressed fallback means loading never fails for want of a compressed format.
- **Regular KTX2** supports Zstd supercompression through `ruzstd`, which `basisu` already brings in.
- **Metadata** uses `wgpu-types` formats. When sRGB is requested, the default view uses the sRGB variant.
- **Upload** uses mip-major data order (`TextureDataOrder::MipMajor`), matching KTX2's layout for arrays and cubes.
- **Validation:** size arithmetic in checked `u64`, data length checked against dimensions, format and mip count, and GEEB's own size caps.

### Meshes

- **Mesh data** is CPU streams for position, normal, tangent (a `vec4` whose `w` gives the handedness), texture coordinates and vertex colours, plus indices.
- **Normalisation on load** (behind the `gltf` feature):
  - Missing normals become flat normals, which needs the mesh unwelded first.
  - Missing tangents are left out for now. Later, where normals and texture coordinates exist, they're generated with MikkTSpace, which the glTF spec asks for and which matches normal maps baked by Blender and most tools. Without texture coordinates, tangents are left out.
  - MikkTSpace may split vertices at tangent seams, so it runs on unwelded triangles and the mesh is re-indexed afterwards.
  - Missing vertex colours become white, so shaders can always read the stream.
  - Normals and tangents are renormalised, with tangent `w` exactly ±1.
- Later, **tangent generation is also a standalone utility**, so meshes built in code get the same tangents as loaded ones.
- **The GPU mesh buffer set** has one vertex buffer per stream plus an index buffer. The binormal is derived in the shader as `cross(normal, tangent.xyz) * tangent.w`.
- *(proposed: `bevy_mikktspace` 1.0 for MikkTSpace: standalone (no Bevy dependency), safe Rust with no dependencies, byte-identical to the C reference, licensed MIT, Apache-2.0 and Zlib.)*

### Audio

- **Sounds are opaque:** a job decodes bytes into a `Sound`, but samples are never exposed.
- **Voices, buses and emitters** are engine-run instances behind a generational `Handle { index, generation }`. They can end on their own (a one-shot finishing), and a stale generation turns a late call into a harmless no-op.
- **Playing late:** a sound only exists once its job finishes, so a cart that wanted it earlier plays it with the time it should have started. The voice starts at the offset it would have reached had it started on time; if that's past the end, it never plays. This keeps music and ambience in sync.
- **Facade:** `Tween { duration, easing }` for parameter changes. Global effects such as an "underwater" low-pass live on a bus that world sounds are routed through. `mint` is used only internally, to convert glam values for Kira.

### Fonts

- An atlas image plus glyph metrics, generated offline. The runtime only needs PNG decoding and a metrics format.
- Two shaders: plain sampling for bitmap fonts, and a distance-field threshold for SDF/MSDF fonts, which scale and work in 3D.
- Runtime TTF, if ever, is a separate feature-gated crate. Complex text shaping is out of scope.

### Browsers

- **Firefox is the development browser.** It's often neglected, so it's used day to day, even if that means enabling things in `about:config`. Most players will be on Chrome, so Chrome is checked regularly and before every web release.
- **WebGPU in Firefox:** shipped on Windows (141) and macOS (147), but still not on by default on Linux in stable or Beta as of 2026-11-21 (stable 160.0.1); Nightly has it on. Development uses Nightly, or `dom.webgpu.enabled` on stable or Beta, plus `gfx.webgpu.ignore-blocklist` if `requestAdapter()` returns null. Linux players on Firefox stable get GEEB's WebGPU-unavailable message, since there's no WebGL2 fallback. Re-check with each Firefox release. Chrome on Linux has WebGPU by default on Intel and NVIDIA, but AMD still needs flags. Firefox's WebGPU implementation is built on wgpu, so native and web share much of the same code.
- **Timers:** Firefox clamps `performance.now()` to 1 ms by default (Chrome to 100 µs), much finer when cross-origin isolated. Players using fingerprinting resistance (`privacy.resistFingerprinting`, LibreWolf, Tor Browser) get coarser timers still. Firefox is therefore the worst case for frame timing, and the one to measure against in milestone 3.
- **HDR:** not supported on web for now; GEEB reports it as unavailable in every browser.
- **Audio:** Firefox blocks audible autoplay until a user gesture, the same constraint milestone 10 already designs for.
- **User activation:** browsers treat key presses, clicks and touches as gestures. Chrome also counts a gamepad button pressed past 75% (seen when the page polls the pad); Firefox doesn't (bugs 1679817 and 1740573). So in Firefox a player with only a pad can't unlock audio or enter fullscreen, which clashes with GEEB assuming a pad. On web, a DOM overlay over the canvas shows a "click or press a key to start" gate before the cart's audio starts; in Chrome a firm pad press also passes it.
- **Panics:** with `panic = "abort"`, a panic after startup freezes the canvas, and the message only reaches the browser console. *(proposed: a panic hook that writes the message into the page over the canvas. The hook still runs before the abort.)*

### Entry points

- `geeb` stays a library, and the game crate owns `main`, written by `geeb_main!` (see "Main loop"). wasm-bindgen runs a binary's `main` as the start function, so `main` is the same on native and web.
- winit 0.31 merged `spawn_app` into `run_app`, which returns immediately on web while the browser keeps running the loop.
- GPU context creation errors arrive asynchronously on every platform. Event loop errors differ: on native, `EventLoop::new` and `run_app` can both fail synchronously (`run_app` returns `ExitFailure` when the display connection fails); on web, `run_app` always returns `Ok(())` and only `EventLoop::new` can fail. Every one of them goes to the same `CartReport` as the asynchronous ones, so cart authors write one report function, and `main` returns `()`.
- Android will need a `cdylib` exporting `android_main`; see `CLAUDE.md`.
- **Packaging:** a single executable, with assets in adjacent folders.

### Licensing for shipped games

- A game binary built with GEEB has to include its dependencies' license texts (MIT, Apache-2.0, BSD, Zlib and so on).
- Symphonia is MPL-2.0. Under MPL-2.0 §3.2, distributing it in a binary, even unmodified, requires telling recipients where its source can be obtained; a notice pointing at its published source is enough.
- Before GEEB's first public release, provide an easy way for carts to generate these notices (e.g. `cargo-about`) and document the MPL requirement. This isn't legal advice; re-check before release.

## Scope

The first version stays small. Anything not needed by the milestones or the first carts waits.

**Build now:**

- The `Cart` trait (`prepare`, `tick`, `draw`, `event`), `CartCtx`, `CartState`, `geeb_main!`, the startup sequence, and `CartReport` with the default printer and the web DOM element.
- The `CartEvent` variants, with the checkpoint, close and exit ordering implemented for window close on desktop.
- The `dt` clamp and `min_dt` tick spacing, with time tracked as `Duration`.
- The virtual framebuffer (`Rgba16Float`, always linear) and GEEB-last present (SDR).
- The virtual pad, with per-tick edge counts, deadzones, and the default keyboard map.
- The generational instance handles.
- Load jobs (`Job<T>`, `Loader`, both executor drivers, the boot job) and PNG decoding, once milestone 9 confirms the design.
- The VFS roots (`/data/`, `/save/`) and synchronous, atomic saves.
- GEEB's logger install.

**Shape now, implement later** (the types, variants or config fields exist, so adding the behaviour isn't a breaking change):

- Player slots and the binding table, with hardcoded default bindings.
- Configurable GPU limits (only the default is used at first).
- HDR output: the config option and available/active reporting exist from the start. The present starts SDR-only, and HDR encoding follows in milestone 4.
- Web saves, with the `visibilitychange` checkpoint and `Exiting(Unloading)`.
- Android readiness: the surface lifecycle, the input backend boundary and the entry-point plan are designed in throughout.

**Later:**

- `dt` smoothing, designed from milestone 3's measurements (high on the list, since `dt` drives motion directly).
- A fixed-step accumulator utility, once a cart needs it.
- Optional `first` and `last` cart hooks (after GEEB's between-tick work but before events, and after submit and present), if a cart's `tick` gets tangled. Default empty methods, so adding them doesn't break carts.
- Mouse input, the virtual cursor and cursor ownership.
- An optional tonemap pass (curve undecided; [later-decisions.md](milestones/later-decisions.md), D16) and the eye adaptation utility, when a cart lights a scene beyond SDR.
- Text input and an on-screen keyboard.
- The rebinding tool.
- VFS mod overlays.
- KTX2 and Basis Universal (milestone 11), when a cart needs larger textures.
- MikkTSpace tangent generation.
- Gizmos, debug overlays beyond text, and custom upscale filters such as a CRT shader.
- HDR output on web.
- Android beyond the bring-up milestone (the gamepad backend and release packaging), Opus, TTF, and parry collision.
- License notice generation, before the first public release.
- Smaller items with no milestone yet (WebGPU error messages that name the fix, the release-build error policy, and others) are in `milestones/later-decisions.md`.

**Not planned:**

- OS shutdown and signal handling.
- Hot reloading, of code or assets: it creates state that can't be reasoned about.
- An editor or fantasy-console layer in the style of Picotron or PICO-8. That would be a separate future project built on GEEB.

## Milestone plan

I build the milestones; you advise, review and write unit tests. Each milestone answers its question by building that part of GEEB for real, and the code is kept. After the milestones, small carts decide what gets built next (`milestones/carts.md`).

- **Why milestones, not spikes** (changed 2026-11-20): spikes felt like drafting each part of GEEB as throwaway code. Milestones keep motivation higher, even though they're slower than writing code that's likely to be discarded.
- **No API is fixed.** GEEB is in alpha, so a finished milestone doesn't preserve any API surface. Later milestones can rework what earlier ones built, the `Cart` trait included.
- **One question per milestone,** done in order. An item stays in a milestone if it's foundation work and gets harder to fix once more code sits on top of it. Anything else moves, to the milestone whose question it answers or to "Later".
- **A milestone that grows splits into lettered parts** (2a, 2b, …), each a self-contained, achievable subgoal, done in order. The milestone keeps its number and its question, so later milestones aren't renumbered. The parts share the milestone's decisions file and working notes, and each part has its own plan and its own entry in "Measured results". When you think a milestone has grown enough to split, ask me rather than splitting it yourself. *(Added 2026-11-27.)*
- **The order is deliberate:**
  - HDR comes before Android: it's the less risky of the two, so Android waits on HDR rather than HDR waiting on Android's packaging and lifecycle unknowns.
  - Device loss comes after HDR, because milestone 4's hal path replaces device creation, and loss has to be tested on the final path.
  - Android comes before the lifecycle milestone. Its lifecycle is the most hostile (the surface is destroyed on suspend, and the process can be killed once stopped), so the lifecycle design gets tested on a device while it's still soft.
- Milestone code goes into GEEB's crates (see "Crate boundaries"), created when a milestone first needs them. Test programs that exercise a milestone through the GEEB API are carts, each its own crate under `carts/`. Fault injection (simulated acquire results, startup delays, surface loss on cue) lives behind `geeb`'s `diagnostics` feature, driven by the steps of a diagnostic cart written in Rust, rather than debug keys.
- Pure measurements that don't belong in GEEB, such as milestone 8's settings comparison or milestone 9's `Rc`-across-await error, can be scratch code that isn't kept. What's kept from those is the result, recorded here.
- Tools: `cargo-deny`, `wasm-bindgen-cli` (exactly matching the `wasm-bindgen` version), binaryen's `wasm-opt`, and `twiggy`.

| # | Milestone | Question | Builds on |
|---|---|---|---|
| 1 | Runtime skeleton | Does one code path survive async GPU setup and surface loss, on native and web? | – |
| 2 | Presentation, in two parts: 2a, presentation paths; 2b, scaling and resizing | Does the virtual framebuffer look right on every platform and scale factor? | 1 |
| 3 | Frame timing baseline, in two parts: 3a, measuring the loop; 3c, frame statistics (3b, hitch compensation, was retired) | What do real frame intervals look like, how much smoothing does `dt` need, and how should the loop treat long blocks? | 1, 2 |
| 4 | HDR output | Can GEEB present HDR correctly on each native platform, with the brightness and metadata each driver needs? | 1, 2 |
| 5 | Device loss | Does a lost device produce exactly one fatal report on native and web, through the final device-creation path? | 1, 4 |
| 6 | Android bring-up | Does the runtime run on a device, and what does Android's lifecycle look like from inside it? | 1, 3 |
| 7 | Lifecycle events | Can each platform, Android included, produce the checkpoint, close and exit semantics, in order? | 1, 6 |
| 8 | WASM size baseline | What does a minimal web build cost, and which settings shrink it? | 1 |
| 9 | Async loading | Does one executor drive load jobs on native threads and between frames on web, and what does a decode cost on web? | 1, 8 |
| 10 | Audio on web | Does Kira work in the browser, and do gesture rules (autoplay, fullscreen) shape the API? | 1, 8 |
| 11 (later) | Basis on WASM | Is `basisu` correct, small and robust in the browser? | – |

**Renumbering:** on 2026-11-21, the old milestone 1 split into 1, 2 and 4 (old 2 → 3, 3 → 5, 4 → 6, 5 → 7, 6 → 8, 7 → 9, 8 → 10). On 2026-11-25, device loss was inserted as 5 (old 5 → 6, 6 → 7, 7 → 8, 8 → 9, 9 → 10, 10 → 11). Notes dated before either use the older numbers. On 2026-11-27, milestone 2 split into parts 2a and 2b, and on 2026-11-29, milestone 3 into 3a and 3b, with no renumbering; a later milestone that builds on a split one builds on all its parts. On 2026-12-01, 3b was retired (hitch compensation went to `milestones/later-decisions.md`, D21), and frame statistics split out of 3a as 3c; 3b's letter isn't reused.

**Measured results:** as milestones finish, their answers go here, replacing speculation elsewhere in this brief.

- **Milestone 1 (done 2026-11-26): yes.**
  - **Where:** one code path ran on native Vulkan (NVIDIA 615.78.08, and RADV on Mesa 26.2.7, both on KWin under Wayland) and on web (Firefox Nightly and Chrome).
  - **Surface and startup:** it survived the surface being destroyed and recreated, including while the GPU request was still pending, and every simulated acquire result.
  - **Background ticks:** the fallback tick kept the cart running with no surface, in minimised windows, and in hidden tabs (about once a second there). Nothing blocked while a window was hidden, on Mesa included.
  - **`dt`:** every checked run's `dt` matched the time since the last tick, clamped to `max_dt`.
  - **Exceptions:** two steps failed on Chrome on the AMD machine, which had fallen back to a software adapter, and they show that fallback's slow frames, not a GEEB fault.
  - **Detail:** `adapter-diagnostics-notes.md`.
- **Milestone 2a (done 2026-11-28): yes, for the encoding.** Scaling and resizing are 2b's.
  - **Where:** native Vulkan on the NVIDIA machine, and Firefox and Chrome, all on KWin under Wayland.
  - **How:** the diagnostic cart uploads a test pattern of known linear values once, copies it into the framebuffer each draw, and the output is read from Spectacle screenshots with HDR and Night Color off.
  - **Both encode paths are exact:**
    - Native encodes through an `*Srgb` surface format, and Firefox in the present shader.
    - Both read linear `f16` 0x32E8 as 128. A missing encode would read 55, and a double encode 188.
    - The grey ramp and a dark gradient show no banding or crushed darks, and values above 1.0 clip to 255.
  - **Chrome reads that patch as 127,** and also reads a plain `#808080` page as 127. The shift is Chrome's compositor, not GEEB (`notes/web.md`).
  - **`f16` storage** keeps 8-bit sRGB palettes exact by theory and a one-off script, so there's no round-trip test (see "The virtual framebuffer").
  - **Surface loss:** the pattern, uploaded once in init, was still drawn after the surface was destroyed and recreated. All nine script steps passed in both browsers.
- **Milestone 2b (done 2026-11-29): yes, for scaling and resizing,** which answers milestone 2 as a whole: yes.
  - **Where:** native Vulkan on the NVIDIA machine, under KWin on Wayland and on X11 through XWayland, and Firefox and Chrome.
  - **How:** the diagnostic cart's test pattern adds a one-pixel border and two one-pixel checkerboards, which show any uneven texel at a glance.
  - **Integer scaling and letterboxing:** the border and checkerboards stayed exact at a range of window sizes, through each scale step, into the bilinear fallback and back, on native and both browsers. The single sampler gave nearest when magnifying and linear when minifying, as designed.
  - **Fractional scaling:** KWin at 132.5% on the HDR monitor came out exact. 132.5% rarely gives round physical sizes, so it's a harder case than the 125% and 150% planned, which weren't needed after it. Browser zoom from 110% to 500% stayed sharp in Firefox and Chrome, with no change in size or position: GEEB's page sizes the canvas at 100%, and zoom shrinks the CSS viewport as it raises `devicePixelRatio`, so the backing size stays the window's physical size.
  - **The clamp:** zoom alone never takes the backing size past the limit, so the clamp was checked with the limit lowered to 1024 in a temporary build. The web stretches the clamped backing store to the canvas, which is why both axes scale together. The native compositors measured show the smaller buffer unscaled. On X11, NVIDIA accepts a swapchain that doesn't match the window, with nothing from the validation layer, and places it top-left. Mesa under X11, and Windows, are unmeasured.
  - **X11 under XWayland:** recreating a lost surface took over 50 ms, past `max_dt`, so the fallback tick ran before the redraw. GEEB behaved as designed, and the diagnostic script's `lost` step now accepts that order. Presents also ran faster than vsync while the window was being resized (`notes/winit.md`); steady-state pacing was exact.
  - **Unit tests** cover the format choice, the clamp, the configuration builder and the viewport layout, including sweeps across surface sizes.
  - **Not done at close:** a spot check of KWin fractional scaling on the AMD machine, which moved to milestone 4, since that milestone runs there anyway.

## Still to evaluate

Check the current state of each option before recommending it.

- **Collision:** parry is the likely choice, for colliders and queries only (shape casts, including nonlinear time-of-impact). The glam version conflict with Kira, and the options, are in `notes/collision.md`.
  - My background is 2D SAT and CCD, plus acceleration structures. My 2D CCD approach raycasts against the Minkowski sum implicitly: cast against each shape placed at the other's vertices and keep the minimum entry and maximum exit, which is exact in 2D. In 3D, edge-edge faces of the Minkowski sum aren't produced by vertex placement, which is what GJK/EPA handles through support functions. I'll be learning GJK, so explain it from the foundations when we get there.

## Open design questions

1. **Device-to-player assignment:** whether every connected device drives player 1 by default (so a single-player game works with whichever controller is picked up), with carts opting into one device per player for multiplayer. Related: on Android, where a gamepad is required, the "connect a controller" message comes from the cart (reading the connected-pad count), since GEEB has no overlay.
2. **`CartCtx`'s encoder borrow:** whether holding the encoder mutably gets in the way of real cart code. Settle it once a second real cart exists.

## Dependency notes

Pins, feature gotchas and dated dependency facts are in `docs/notes/` (see `index.md`), one note per library or platform. `Cargo.toml` and `deny.toml` are the source of truth for what's actually pinned.
