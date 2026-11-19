# GEEB design brief

GEEB's working design: the agreed design, scope, the spike plan, open questions and dependency notes. The standing rules live in [`CLAUDE.md`](../CLAUDE.md). Where the two disagree, `CLAUDE.md` wins on rules and the repository wins on what's actually built. This brief is frozen until the spikes report back: change it only to record what a spike found.

As in `CLAUDE.md`, "I" means me, the engine's author, and "you" means the assistant.

The design below is agreed in principle: it's the default to build on, and when my code deviates from it, we discuss it then and the code wins. Items marked *(proposed)* came from the assistant and aren't agreed yet.

## Design

### Crate boundaries

Split into a separate crate only where that isolates a heavy dependency or a cargo feature. Everything else is a module.

| Crate | Role | Notes |
|---|---|---|
| `crates/geeb` | Runtime and main loop, winit glue (in a `platform` module), the load-job executor, re-exports including `geeb::wgpu` | The only crate that depends on winit and `tracing` |
| `crates/geeb_render` | GPU setup, the virtual framebuffer, the final present and the overlay | Takes a `SurfaceTarget`; no winit |
| `crates/geeb_draw` *(proposed name)* | Rendering utilities: the 2D batcher, text, pre-made shaders, mesh buffers, texture upload, the tonemap pass, eye adaptation | Records into passes the cart owns. Depends on wgpu and `geeb_assets` types, not on the runtime, so it's usable on its own |
| `crates/geeb_audio` | Kira facade | Never re-exports Kira types |
| `crates/geeb_input` | Key and button enums, the virtual pad (and later the cursor), gamepad backends, bindings | No winit |
| `crates/geeb_assets` | Pure decoders from bytes to CPU data | Uses `wgpu-types` for formats rather than full wgpu, so it stays light enough to fuzz in isolation |
| `platform/*` | Isolated unsafe crates, such as a future `geeb_android_jni` | Omit `forbid(unsafe_code)` |
| `geeb_collide` | Later; wraps parry | Behind a feature |

Features on `geeb`: `audio` and `draw` (both default), `ktx2`, `gltf`, and later `collide` and `ttf`.

### Main loop and the `Cart` trait

```rust
/// The game's entry points, called by the runtime.
pub trait Cart {
    /// Runs per-frame logic and renders into the virtual framebuffer, for a
    /// frame `dt` seconds long.
    fn frame(&mut self, ctx: &mut FrameContext, dt: f32);

    /// Handles a lifecycle event. Does nothing by default.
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

**Frames:**

- There's no engine-level fixed step: one `frame` per displayed frame, with a variable `dt`, as in Love2D. Determinism isn't a goal (no replays or lockstep networking).
- `frame` is always called, including while suspended. The cart always renders into the virtual framebuffer; GEEB skips presenting when there's no surface, and the frame context says whether this frame will be presented.
- A fallback tick (`ControlFlow::WaitUntil`) drives `frame` while there's no surface to request redraws.
- All contexts can request control actions (exit, fullscreen, cursor grab, window title). The runtime applies them after the callback returns.
- **Fixed steps are the cart's business.** Carts that want one (Tetris-style logic, physics) run their own accumulator inside `frame`, and physics substeps are up to them. They should read input once per frame, outside the step loop, and feed it into the steps; otherwise every substep sees the same press. A small fixed-step accumulator utility comes later, once a cart shows the need.

**`dt` bounds and smoothing:**

- `dt` is clamped to a maximum (e.g. 1/20 s). After a hitch the game slows down rather than jumping, and nothing moves further in one frame than the clamp allows. That bounds misbehaviour, but doesn't remove frame-rate dependence: integration error still varies with `dt` (a jump can be slightly higher at 144 Hz than at 60 Hz), and carts that care use exact formulas or substep.
- Time is tracked in integer nanoseconds or `Duration`; `dt` is handed out as `f32`.
- The clock is a `cfg`-gated GEEB `Instant`: `std::time::Instant` on native, `performance.now()` through `web-sys` on web.
- On web, `performance.now()` is coarsened (1 ms in Firefox and 100 µs in Chrome without cross-origin isolation, plus jitter; see "Browsers"), and WebGPU has no presentation timing. COOP/COEP headers restore precision; if spike 7 ends up needing them for an AudioWorklet backend, timing improves as a side effect.
- *(proposed: the clamp's config field is `max_dt`.)*
- **`dt` smoothing** is designed from spike 2's measurements. It matters more without a fixed step, since timer jitter shows up directly as stutter. The direction: an exponentially weighted moving average (EWMA) of frame intervals estimates the refresh period, ignoring hitches and resetting on discontinuities; raw `dt` is snapped to a whole multiple of that period when within tolerance; and a residual keeps total game time tracking wall time.

**Startup sequence:**

1. `can_create_surfaces`: create the window and surface. If the GPU is `Unrequested`, request the adapter then the device (with the surface as `compatible_surface`) as one future, and move to `Pending`.
2. The result always arrives through an `EventLoopProxy` user event, on native too (`pollster` drives it there, `spawn_local` on web).
3. `proxy_wake_up`: the GPU becomes `Ready`. Create the virtual framebuffer, and configure the surface if one exists.
4. In the same handler, cart init runs (`Waiting` becomes `Running`).

If the surface was destroyed while `Pending`, init still runs; the surface is configured on the next `can_create_surfaces`. Before init, the runtime tracks resize and focus state itself, a close request exits directly, and input is ignored.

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

| | `FrameContext` | `EventContext` |
|---|---|---|
| Control (exit, fullscreen, cursor grab, title) | ✓ | ✓, plus cancelling a close |
| Input | ✓ | – |
| Audio | ✓ | ✓ (e.g. pausing on `Suspended`) |
| Starting load jobs | ✓ | – |
| Save read and write | ✓ | ✓ (for `Checkpoint`) |
| GPU device, queue and encoder | ✓ | – |
| The virtual framebuffer | ✓ | – |
| Whether this frame will be presented | ✓ | – |

- `frame` gets a shared encoder that GEEB submits before its present. Carts can also create and submit their own.

### Events, checkpoints and exit

```rust
/// Something that happened outside the normal frame flow.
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
- All events are delivered before the next `frame`.
- `Checkpoint` is the single place to save. Carts that save there are correct everywhere without knowing each platform's lifecycle.
- Event order:
  - backgrounding: `Checkpoint(Suspending)`, then `Suspended` where the surface actually goes away
  - window close: `CloseRequested`, then if not cancelled `Checkpoint(Exiting)`, `Exiting(WindowClosed)`
  - page unload (web): `Checkpoint(Exiting)`, `Exiting(Unloading)`

**Where checkpoints come from:**

- **Desktop:** only before an exit GEEB sees, such as a window close. Desktop doesn't suspend, and minimising isn't a suspend. winit 0.31's `exiting` callback is the hook for `Exiting`.
- **Web:** `beforeunload` and `unload` are unreliable, especially on mobile, so `Checkpoint(Suspending)` fires when the page becomes hidden (`visibilitychange`), with `pagehide` as a backstop.
- **Android (later):** the process can't be killed until `onStop` has returned, but winit doesn't expose `onStop`, so the checkpoint goes on winit's `suspended` (`onPause`), which always comes first. It fires more often (e.g. multi-window focus changes); carts can skip a save when nothing changed. Android has no real exit event. System Back (the button or gesture) produces `CloseRequested`: the cart can cancel it (to open a pause menu, say), and otherwise GEEB finishes the activity through the usual checkpoint and exit order.

**OS shutdown and signals** aren't handled. On desktop, the OS may end the game without a checkpoint on shutdown, logoff or a termination signal; carts that care should also save at natural points. If this is revisited: Windows terminates a process once it returns from `WM_ENDSESSION`, so a checkpoint would need a window subclass hook (a `platform/` crate) or winit support; Unix needs a handler crate such as `ctrlc` or `signal-hook`.

### Rendering and presentation

- **Utilities, not composition:** GEEB's 2D batcher, text renderer, pre-made shaders and pass helpers live in their own crate (`geeb_draw`) and record into passes the cart owns (e.g. taking `&mut wgpu::RenderPass<'_>` plus a target description). GEEB never merges its passes with the cart's.
- **Minimal defaults:** a 2D sprite and shape batcher; for 3D, mesh buffer creation, an unlit textured or vertex-coloured shader, and a camera. Everything else goes through raw wgpu.
- **Limits:** start from the WebGPU spec defaults, tuned for mobile Vulkan 1.1 later against vulkan.gpuinfo.org data. Carts can request more through config. *(proposed: if the adapter can't provide them, startup fails with a `StartError::Gpu` naming the limit.)*

**The virtual framebuffer:**

- **Default:** a fixed 640×360, integer-scaled and letterboxed as needed. 360 scales evenly to 720p, 1080p, 1440p and 2160p.
- **Small windows:** below 640×360, GEEB falls back to a bilinear downscale, the only graceful option.
- **Fractional scaling:** integer scaling is computed in physical pixels, so fractional desktop scaling (KWin at 125% or 150%) and browser zoom don't blur or shimmer pixel art. On web, the canvas's backing size has to match device pixels exactly.
- **Width adaptation (opt-in):** the height stays 360, integer-scaled, and the width follows the window. Intended for games that can handle a variable width, such as most 3D games.
- **Custom resolution:** any size, including one matching the window. Native resolution still renders to a GEEB-owned target (one full-screen copy), keeping a single path.
- `Event::Resized` only fires when the canvas follows the window.
- **Format:** always `Rgba16Float`, in linear light, whatever the surface uses or whether output is HDR, so carts build pipelines once. It blends in linear space, as an sRGB-format target would, so SDR carts look the same. It costs 8 bytes per pixel instead of 4: under 2 MB at 640×360, about 66 MB at native 4K.
- A unit test checks that all 256 8-bit sRGB values round-trip exactly through linear `f16`, which matters for pixel-art palettes.
- **Encoding:** linear by default. Carts can opt into an sRGB-encoded framebuffer for gamma-space blending, the classic look a lot of retro and pixel art is made for (and Love2D's default). In that mode carts sample textures without sRGB decoding, and GEEB's present decodes before mapping to the surface. *(proposed: linear stays the default.)*
- **Depth:** GEEB can provide a matching depth target on request, created on first use and resized with the framebuffer.
- It lives as long as the device, so it survives surface loss.

**GEEB draws last:**

- After `frame` returns, GEEB scales the framebuffer onto the surface, then draws its overlay. Queue submissions execute in order, so carts can submit freely during `frame`.
- For now the overlay only holds startup errors (on web) and debug text. Later it can hold an on-screen keyboard and the rebinding tool.
- With no surface, the present and overlay are skipped.

**HDR output:**

- wgpu (since 30) lets a surface be configured with an explicit colour space (`SurfaceConfiguration::color_space`). The default, `SurfaceColorSpace::Auto`, never picks HDR; `is_hdr()` classifies a colour space, and `Surface::display_hdr_info` reports the display's peak and SDR-white brightness. wgpu doesn't tonemap or gamut-map: whatever is written to the surface must already be encoded for its colour space.
- **GEEB's present does the mapping.** It picks the surface colour space (extended linear scRGB, PQ, or plain sRGB) and encodes the framebuffer for it. Carts never deal with surface colour spaces.
- **Framebuffer convention:** display-referred linear light, where 1.0 is SDR reference white ("paper white") and values above 1.0 are HDR headroom. Anything that needs compressing into the display's range, such as a 3D scene's lighting, is tonemapped by the cart before it reaches the framebuffer (see below). The present only encodes, clipping what the display can't show (everything above 1.0 on SDR).
- **Headroom:** GEEB exposes the output headroom (peak ÷ SDR white; 1.0 when output is SDR), so tonemap passes and carts can scale highlights and bloom to suit. It comes from `display_hdr_info` where the display reports it, and a player setting overrides it (for calibration) or stands in where it isn't reported.
- GEEB's overlay renders at SDR white, not peak, so its UI isn't uncomfortably bright. Carts' own UI follows the same convention automatically.
- **HDR is opt-in twice:** the cart enables it in config, and the player can turn it off (many prefer SDR, or have badly calibrated displays). GEEB reports whether HDR is available and whether it's active; the cart's settings decide.
- **Platforms:** Windows (DX12 or Vulkan) through scRGB; Linux only on Wayland, with compositor and driver support; not on web for now (GEEB reports HDR as unavailable there; support is limited anyway, with Chrome's HDR canvas and nothing in Firefox, and it can be added later without affecting carts); Android later, device-dependent.

**Tonemapping and exposure:**

- Tonemapping is a utility pass in `geeb_draw`, not part of the present. A 3D cart renders its scene into its own `Rgba16Float` target (about 1.8 MB at 640×360), runs the tonemap pass from there into the framebuffer with an exposure, then draws its UI on top. 2D carts skip it, and their colours land as authored.
- Doing it in the present would expose and tonemap the UI along with the scene (a HUD that brightens in dark rooms). Fixing that there would need a second UI layer composited by the present, which is more API than one utility call.
- Exposure is a parameter of the pass, set by the cart each frame.
- **Curves:** Khronos PBR Neutral first. It's 1:1 below its knee and only compresses highlights above it, so SDR-authored textures look as authored under neutral lighting. ACES follows later. Both target the output headroom. Khronos only specifies sRGB output so far, so Neutral's HDR variant (the shoulder moved up to the headroom) is GEEB's own.
- **Custom tonemappers** need no plug-in API: the cart writes its own pass in place of the utility, reading the headroom.
- **Eye adaptation** is a utility too: GEEB measures and the cart decides. A compute pass builds a log-luminance histogram of the scene target and reads it back asynchronously; arriving a frame or two late doesn't matter at adaptation speeds. The cart turns it into exposure with its own policy (speed, clamps, compensation, metering range). A histogram can meter on a percentile range, ignoring the brightest and darkest bins, which a mip-chain average can't. Compute shaders are available on every target, since there's no WebGL2 path.

### Input

- **Players:** any number. GEEB targets single-player games first; multiplayer carts work out their own control schemes on top of the player slots.
- **The virtual pad:** d-pad; A, B, X, Y; two analog sticks, which click (L3 and R3); left and right shoulders; left and right triggers (analog, with edges through hysteresis); start and select. No menu or home button (the OS or Steam reserves it) and no gyro.
- **A pad, not a keyboard:** GEEB's model assumes a pad, and carts prompt with pad button names or glyphs rather than key letters. The keyboard is second class: it maps onto the pad by physical key and covers only the part without sticks (see "Keyboard" below).
- **Bindings:** a standard binding format, with hardcoded defaults at first. A rebinding tool comes later; it would store the logical key label at capture time, for display. Carts can also rebind internally. *(proposed: bindings persist under `/save/`.)*
- **No mouse or virtual cursor for now.** A mouse option may come later, though it would take the right hand off the keyboard map. The cursor design for later: exactly one cursor, driven by the mouse or a stick (the mouse never maps onto a stick), owned by player 1 by default, and handed to another player or shared by the cart (`CursorOwner::Player(id)` or `CursorOwner::Shared`).
- **No text input for now.** Games that need text entry implement it themselves. `Event::Text` and an on-screen keyboard can be added later without breaking carts.
- **Android** *(later)* requires a gamepad, with no on-screen controls for now. With no pad connected, the player needs telling and a way out. System Back is the way out (see "Events"); who shows the message is part of open question 1.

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

- Button edges are counted since the last frame, so a tap that starts and ends within one frame still registers, and a double tap can be seen. Counts saturate rather than wrap.

  ```rust
  /// The state of one button, as seen by the runtime.
  struct ButtonState {
      /// Whether the button is currently held.
      down: bool,
      /// The number of presses since the last frame, saturating.
      pressed: u8,
      /// The number of releases since the last frame, saturating.
      released: u8,
  }
  ```

- Where several keys or devices drive one button (every device on player 1, say), `down` is held while any source holds it, and the counts come from transitions of that combined state. Pressing a second source while the first is held isn't a second press.
- When the mouse arrives, relative inputs (motion, scroll) will accumulate per frame the same way.
- Analog triggers produce edges through a hysteresis threshold at ingestion (e.g. down above 0.6, up below 0.4).
- Sticks default to a 15% radial inner deadzone and a 5% outer deadzone (above 0.95 counts as full), with the output rescaled between them so it ramps from zero. Both are configurable per stick and can be zero. Whether gilrs applies its own deadzone is mine to check.

**Gamepad backends:**

- `GamepadId(u32)`, a positional `Button` enum, and an `Axis` enum with triggers as `0..=1` axes.
- The backend boundary is one `GamepadEvent` enum (`Connected`, `Disconnected`, `Button`, `Axis`); front-end state is derived only from those events.
- gilrs on Windows, Linux and web; winit has no gamepad support.
- Android later: gilrs doesn't support it and winit doesn't expose gamepad events there. Android reports buttons as key events (distinguished by input source) and sticks and triggers as motion events, and can re-emit unhandled gamepad events as keyboard events, so the backend must filter those out of keyboard input. Hotplug may need JNI, in a `platform/` crate. The backend must also mark every pad key event handled: unhandled ones fall through to the system's defaults, where B can act as Back and close the game.

### Assets and I/O

Loading runs as **load jobs**: async Rust, where the compiler turns each job into a state machine and GEEB's small executor drives it. Only jobs ever `.await`; the cart's `frame` and `event` stay synchronous, so the async surface is a handful of functions.

```rust
/// Starts a load job. `f` runs once, and its future runs on a worker thread (native) or between frames (web).
fn load<T, F, Fut>(ctx: &mut FrameContext, f: F) -> Job<T>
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

- A job reads files through its `Loader`, decodes them with `geeb_assets`'s pure decoders, and returns whatever the cart wants: one image, a model with its textures, a whole level. The cart checks the `Job` in `frame` and takes the result once it's ready. A job that wants to deliver partial results sends them over its own channel.
- **Dependencies are ordinary code.** A glTF loader is an `async fn` that reads the `.gltf`, then the buffers and images it names; a level loader awaits several of those. *(proposed: a path-resolve helper on `Loader`, since glTF URIs are relative to the `.gltf` file. Embedded `data:` URIs and GLB files need no further reads.)*
- **Errors:** `?` works throughout, and a failure lands on the `Job`.
- **Cancellation:** dropping the `Job` drops the future wherever it's paused. Destructors run, and outstanding reads cancel their requests. Work already running between awaits finishes first.
- **Order:** a job's own steps happen in program order, except where the code deliberately runs things concurrently. `read_many` covers concurrent reads; GEEB ships a small `join_all` for running sub-loaders concurrently, so carts don't need the `futures` crate.
- **When results appear:** whenever they're ready. On native, jobs run on worker threads, so a `Job`, or anything a job shares through its own `Arc` or channel, can change at any point, including mid-frame. On web, jobs only run between frames. GEEB doesn't latch results at frame boundaries: it can't latch state a job shares on its own, and determinism isn't a goal. Native is therefore the stricter environment for timing assumptions, which suits testing on desktop.
- **Never wait for a job inside a callback.** Carts check jobs and return control to GEEB; they never spin or block until a result appears. On native a busy-wait only stalls the frame, because the worker carries on; on web it hangs the page, because the job can't make progress while the frame runs. GEEB can't detect or prevent this, for the same side-channel reason, so its docs have to carry the guidance. (The `Send` bound does rule out one related deadlock: a `MutexGuard` isn't `Send`, so a job can't hold a lock across an `.await`.)
- **No caching by path:** reading the same path twice reads it twice. Carts can cache if they want.
- **The boot job:** `Config` can hold one job that runs before init, overlapping the GPU request; init receives its result directly. It's meant for a small boot set (loading-screen art, fonts, title music), not a whole game.
- **GPU upload** happens in the cart's `frame`, from the job's CPU data, with GEEB utilities for the common cases (a texture from an image, a mesh buffer set from mesh data).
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
- Spike 6 and the load thrasher measure what a decode actually costs on web, so this guidance can give a concrete rule of thumb (for example, the cost of a 1024² PNG in Firefox).
- `yield_now` only helps loops the cart writes itself; GEEB's decoders are synchronous.
- Escape hatches, only if a real cart proves them necessary: decoding in a web worker (a second wasm instance, passing buffers back), or letting the browser decode PNGs (`createImageBitmap`).

**Saving and robustness:**

- **Saving is synchronous** on every platform (`std::fs` on native, `localStorage` with base64 on web, OPFS only if needed), so a save made during a checkpoint completes before the process can be killed.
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
- **Basis target formats** are chosen from the adapter's supported formats, captured at startup (the loader never needs the device): BC7, then ASTC, then ETC2, then RGBA8, with channel-aware choices (BC5 for two channels, BC4 for one). The uncompressed fallback means loading never fails for want of a compressed format.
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
- **WebGPU in Firefox:** shipped on Windows (141) and Apple Silicon macOS, but not yet enabled by default on Linux in stable as of mid-2026; Nightly has it on. On stable Linux it may need `dom.webgpu.enabled` (and possibly `gfx.webgpu.ignore-blocklist`). Re-check the current state before relying on this. Firefox's WebGPU implementation is built on wgpu, so native and web share much of the same code.
- **Timers:** Firefox clamps `performance.now()` to 1 ms by default (Chrome to 100 µs), much finer when cross-origin isolated. Players using fingerprinting resistance (`privacy.resistFingerprinting`, LibreWolf, Tor Browser) get coarser timers still. Firefox is therefore the worst case for frame timing, and the one to measure against in spike 2.
- **HDR:** not supported on web for now; GEEB reports it as unavailable in every browser.
- **Audio:** Firefox blocks audible autoplay until a user gesture, the same constraint spike 7 already designs for.
- **User activation:** browsers treat key presses, clicks and touches as gestures, but not gamepad presses. Firefox and WebKit both have open bugs for this. So a player with only a pad can't unlock audio or enter fullscreen, which clashes with GEEB assuming a pad. *(proposed: on web, GEEB's overlay shows a "click or press a key to start" gate before the cart's audio starts.)*
- **Panics:** with `panic = "abort"`, a panic after startup freezes the canvas, and the message only reaches the browser console; the overlay only covers startup errors. *(proposed: a panic hook that writes the message into the page over the canvas. The hook still runs before the abort.)*

### Entry points

- `geeb` stays a library, and the game crate owns `fn main()`. wasm-bindgen runs a binary's `main` as the start function, so `main` is the same on native and web.
- `geeb`'s run function uses `run_app` on native and `spawn_app` on web.
- Android will need a `cdylib` exporting `android_main`; see `CLAUDE.md`.
- **Packaging:** a single executable, with assets in adjacent folders.

### Licensing for shipped games

- A game binary built with GEEB has to include its dependencies' license texts (MIT, Apache-2.0, BSD, Zlib and so on).
- Symphonia is MPL-2.0. Under MPL-2.0 §3.2, distributing it in a binary, even unmodified, requires telling recipients where its source can be obtained; a notice pointing at its published source is enough.
- Before GEEB's first public release, provide an easy way for carts to generate these notices (e.g. `cargo-about`) and document the MPL requirement. This isn't legal advice; re-check before release.

## Scope

The first version stays small. Anything not needed by the spikes or the first carts waits.

**Build now:**

- The `Cart` trait, `CartState`, the startup sequence, and `StartError` with the default printer.
- The `Event` enum, with the checkpoint, close and exit ordering implemented for window close on desktop.
- The `dt` clamp, with time tracked in integer nanoseconds.
- The virtual framebuffer (`Rgba16Float`, with the sRGB-encoding option), GEEB-last present (SDR), and the overlay for startup errors and debug text only.
- The virtual pad, with per-frame edge counts, deadzones, and the default keyboard map.
- The generational instance handles.
- Load jobs (`Job<T>`, `Loader`, both executor drivers, the boot job) and PNG decoding, once spike 6 confirms the design.
- The VFS roots (`/data/`, `/save/`) and synchronous, atomic saves.
- GEEB's logger install.

**Shape now, implement later** (the types, variants or config fields exist, so adding the behaviour isn't a breaking change):

- Player slots and the binding table, with hardcoded default bindings.
- Configurable GPU limits (only the default is used at first).
- HDR output: the config option and available/active reporting exist from the start. The present starts SDR-only, and HDR encoding follows once spike 1 has confirmed it on the test machines.
- Web saves, with the `visibilitychange` checkpoint and `Exiting(Unloading)`.
- Android readiness: the surface lifecycle, the input backend boundary and the entry-point plan are designed in throughout.

**Later:**

- `dt` smoothing, designed from spike 2's measurements (high on the list, since `dt` drives motion directly).
- A fixed-step accumulator utility, once a cart needs it.
- Optional `first` and `last` cart hooks (after GEEB's between-frame work but before events, and after submit and present), if a cart's `frame` gets tangled. Default empty methods, so adding them doesn't break carts.
- Mouse input, the virtual cursor and cursor ownership.
- The tonemap pass (Khronos PBR Neutral, then ACES) and the eye adaptation utility, when a cart lights a scene beyond SDR.
- Text input and an on-screen keyboard.
- The rebinding tool.
- VFS mod overlays.
- KTX2 and Basis Universal (spike 8), when a cart needs larger textures.
- MikkTSpace tangent generation.
- Gizmos, debug overlays beyond text, and custom upscale filters such as a CRT shader.
- HDR output on web.
- Android beyond the bring-up spike (the gamepad backend and release packaging), Opus, TTF, and parry collision.
- License notice generation, before the first public release.

**Not planned:**

- OS shutdown and signal handling.
- Hot reloading, of code or assets: it creates state that can't be reasoned about.
- An editor or fantasy-console layer in the style of Picotron or PICO-8 (for example, for developing on a low-power handheld). That would be a separate future project built on GEEB.

## Spike plan

I write the spikes; you advise, review and write unit tests. Spikes are time-boxed, throwaway experiments: what we keep is the answer, not the code. After the spikes, small carts decide what gets built next (see "Carts after the spikes").

- One question per spike, done in order. Spikes 2 to 7 reuse spike 1's winit and wgpu shell; spike 3 runs it on Android.
- Android comes before the lifecycle spike on purpose. Its lifecycle is the most hostile (the surface is destroyed on suspend, and the process can be killed once stopped), so the lifecycle design gets tested on a device while it's still soft.
- They live in `spikes/*` as workspace members (add `"spikes/*"` to `members` when the first one starts), sharing the lockfile and deny config. Anything that goes through the GEEB API belongs in `crates/geeb/examples/` instead.
- Tools: `cargo-deny`, `wasm-bindgen-cli` (exactly matching the `wasm-bindgen` version), binaryen's `wasm-opt`, and `twiggy`.

| # | Spike | Question | Builds on |
|---|---|---|---|
| 1 | Runtime and presentation | Does one code path survive surface loss and async GPU setup, on native and web? | Nothing |
| 2 | Frame timing baseline | What do real frame intervals look like on native and web, and how much smoothing does `dt` need? | 1 |
| 3 | Android bring-up | Does the runtime run on a device, and what does Android's lifecycle look like from inside it? | 1, 2 |
| 4 | Lifecycle events | Can each platform, Android included, produce the checkpoint, close and exit semantics, in order? | 1, 3 |
| 5 | WASM size baseline | What does a minimal web build cost, and which settings shrink it? | 1 |
| 6 | Async loading | Does one executor drive load jobs on native threads and between frames on web, and what does a decode cost on web? | 1, with 5's baseline |
| 7 | Audio on web | Does Kira work in the browser, and do gesture rules (autoplay, fullscreen) shape the API? | 1, with 5's baseline |
| 8 (later) | Basis on WASM | Is `basisu` correct, small and robust in the browser? Run when KTX2 support comes back. | Nothing |

### Spike 1: runtime and presentation

**Dependencies:** wgpu (no defaults; `std`, `wgsl`, `vulkan`, `dx12`, `webgpu`), winit (exact beta pin), `pollster` (native), and `wasm-bindgen`, `wasm-bindgen-futures` and `web-sys` (web). The `tracing` bridge goes in with winit.

**Done when:**

- It builds and runs on native and web (Firefox first, then Chrome), setting up the web pipeline later spikes reuse (`wasm-bindgen-cli`, a host page, a local server). Record which Firefox version and `about:config` settings WebGPU needed on Linux.
- Startup follows the designed sequence: the GPU result arrives through the proxy on both platforms, and a stand-in for cart init runs only once the GPU is ready.
- A debug key destroys and recreates the surface, both normally and while the device request is still pending (using an artificial delay).
- A texture uploaded before the recreation is drawn again afterwards.
- The virtual framebuffer works: fixed 640×360 with letterboxing, width adaptation, the bilinear fallback below 640×360, and the sRGB-encoding option. It survives surface recreation.
- Output stays pixel-exact at fractional scale factors: KWin at 125% and 150%, and browser zoom on web, where the canvas's backing size matches device pixels exactly.
- On web, a deliberate panic after startup is tried, to see whether a panic hook can show the message in the page rather than only in the console.
- A lost or outdated surface is reconfigured, a timeout skips the frame, and a zero-size window is never configured.
- It requests the WebGPU spec default limits and logs the adapter's real limits.
- **HDR:** configure an HDR colour space and draw values above 1.0 on both Linux test machines (Arch with KWin on Wayland, one NVIDIA and one AMD), and on Windows if one is available. On web, check that HDR is reported as unavailable and the SDR path is used. Log `display_hdr_info`.

This feeds the context design and confirms the `Rgba16Float` framebuffer, the optional depth target and the HDR path work in practice.

### Spike 2: frame timing baseline

**Dependencies:** none beyond spike 1.

**Done when:**

- GEEB's `Instant` works on both platforms.
- Raw frame intervals under Fifo are logged on native and web (Firefox and Chrome), at 60 Hz and on a high-refresh display if available, including Firefox with `privacy.resistFingerprinting` enabled. These numbers are the input for the smoothing design.
- Motion driven directly by `dt` is compared with and without a candidate smoothing (EWMA period estimate, snapping, residual), to choose the weight and tolerance, and to confirm game time tracks wall time over a long run.
- After an artificial 200 ms stall, and after the tab has been hidden for a while, the clamp takes effect.
- Something visibly moves (a scrolling square), so stutter can be judged by eye as well as in numbers.

### Spike 3: Android bring-up

How to build and package for Android (the tooling, and NativeActivity or GameActivity through `android-activity`) is decided when we get here. The activity choice also decides how the later gamepad backend receives events.

**Dependencies:** decided along with the packaging approach.

**Done when:**

- A build deploys to a device and runs spike 1's shell. The surface is created on resume, destroyed on suspend and recreated afterwards, with GPU resources surviving, and the framebuffer is letterboxed at a phone aspect ratio.
- Spike 2's timing cart runs on the device, and its frame intervals are recorded alongside desktop and web.
- The order of winit's lifecycle callbacks on suspend, resume and Back is logged, as input to spike 4.
- CI checks the Android target from here on, so it keeps building.

Input and audio on the device aren't part of this spike. Audio gets checked during spike 7, and input arrives with the gamepad tester (see "Carts after the spikes").

### Spike 4: lifecycle events

**Dependencies:** none beyond spikes 1 and 3.

**Done when:**

- On desktop, closing the window produces `CloseRequested`, which can be cancelled; if it isn't, `Checkpoint(Exiting)` then `Exiting(WindowClosed)` follow, in logged order.
- On web, hiding the page and `pagehide` produce checkpoints, in Firefox and Chrome. Test a tab switch, a tab close, and backgrounding a mobile browser if a phone is to hand. A `localStorage` write made in the checkpoint survives.
- On Android, backgrounding produces `Checkpoint(Suspending)` then `Suspended`, and resuming produces `Resumed` with a new surface. A save made in the checkpoint survives the process being killed while backgrounded (`adb shell am kill`). System Back produces `CloseRequested`.
- An atomic save is never left corrupted when the process is killed mid-write (`kill -9` in a loop).

### Spike 5: WASM size baseline

**Dependencies:** none beyond spike 1.

**Done when:**

- A size table compares `opt-level` `s` and `z`, fat and thin LTO, and `wasm-opt -Os` and `-Oz`, each raw, gzipped and brotli-compressed.
- `twiggy top` shows where the space goes.
- The effect of `log`'s `release_max_level_warn` and of nightly `panic_immediate_abort` is measured (measure only; don't adopt).
- The chosen settings and baseline are recorded in this brief, so later work can report its size cost against it.

### Spike 6: async loading

**Dependencies:** `png` (no defaults), for real decodes. Everything else comes from spike 1.

**Done when:**

- One executor runs jobs on a native worker pool and between frames on web, behind one API, with wakers from `std::task::Wake` and no unsafe code.
- A job reads with `read` and `read_many`, decodes PNGs, and returns its result through `Job<T>`. A nested `async fn` loader (standing in for glTF: one file naming others) works, and so does `join_all`.
- On web, fetches run as local tasks and wake `Send` jobs; no JS object lives inside a job.
- Dropping a `Job` mid-load cancels its outstanding reads, on both platforms.
- A boot job finishes before a stand-in init runs, overlapping the GPU request.
- Frame times on web are recorded while decoding PNGs of increasing size (256² up to 2048²) in Firefox and Chrome. These numbers give the web loading guidance its rule of thumb.
- A job that holds an `Rc` across an await is tried, to see how bad the compiler error is and what the docs need to say about it.
- If the Android build is still current, a job reads from APK assets (the `Apk` source).
- The size increase over spike 5's baseline is recorded.

### Spike 7: audio on web

**Dependencies:** kira (no defaults; `cpal`, `ogg`, `vorbis`), which pulls in cpal, Symphonia, glam, mint and `pastey` (a proc macro). Linux needs the alsa-lib headers. It reuses spike 1's shell for the user gesture browsers require before audio.

**Done when:**

- Audio plays after the first click. Find out whether the manager can be created before the gesture and resumed, or must be deferred; if deferred, GEEB has to queue commands until audio is ready.
- Whether a gamepad press unlocks audio is checked in Firefox and Chrome. If it doesn't, as the open browser bugs suggest, the design of the web start gate (see "Browsers") is settled here.
- Fullscreen requested through a control action, in the frame after a key press, works in Firefox and Chrome. If the gesture has expired by the time GEEB applies the action, GEEB needs to request it inside the browser's input handler instead.
- A bus with a low-pass filter, a tweened parameter, and a moving spatial emitter with a listener all work on web, in Firefox and Chrome.
- Sounds load from in-memory bytes.
- Sounds are decoded inside a load job.
- A sound played late, with the time it should have started, begins at the right offset, or not at all if it would already have finished.
- The frame-stall threshold for dropouts is measured (e.g. a 50 ms hitch every N frames).
- The size increase over spike 5's baseline is recorded.
- If the Android build is still current, Kira also plays on the device.

**Decision point:** if cpal's main-thread web backend drops out badly, the alternative is an AudioWorklet backend. That needs WASM threads, meaning nightly `-Zbuild-std` plus COOP/COEP headers. That's my decision; don't adopt it silently.

### Spike 8 (later): Basis on WASM

Run when KTX2 support comes back, once a cart needs larger textures.

**Dependencies:** `basisu` (exact pin; no defaults; `std`, `zstd`, pulling in `ruzstd`). Dev-only: `wasm-bindgen-test`.

**Done when:**

- WASM output is byte-for-byte identical to native golden files. The corpus is generated with the upstream basisu CLI or `toktx`, and covers ETC1S and UASTC, with and without Zstd, with mipmaps, and with sizes that aren't multiples of 4. Targets: RGBA32, BC7, ETC2, ASTC 4x4.
- Size is measured for RGBA32 only against all formats, to see whether LTO strips unused transcoders.
- The amount of `unsafe` in `basisu` is counted.
- A `cargo-fuzz` target (bytes, then parse, then transcode the smallest mip to RGBA32) has run for some hours, looking for panics, huge allocations from declared dimensions, and hangs. It lives in `fuzz/`, excluded from the workspace, and runs with `cargo +nightly fuzz`. Run Miri on tiny images if unsafe code is found.

### Carts after the spikes

Small real programs, built on the GEEB API (in `crates/geeb/examples/`), that decide what GEEB needs next.

**Diagnostic carts**, kept around as tools:

- **Gamepad tester:** every virtual pad input live, with press counts, trigger hysteresis, deadzones before and after, and pads connecting and disconnecting. It exercises the whole input path, is where the keyboard map gets tried by feel, and is where open question 1 (device-to-player assignment) gets settled. It runs on native and on web, in Firefox and Chrome, which is where gilrs's web backend gets checked: Firefox only exposes a pad after a button press while the page is visible, and button mappings and triggers there are otherwise untested. It's also where I check whether gilrs applies its own deadzone. Porting it to Android is the Android input milestone. After spike 1.
- **Pixel diorama:** a static pixel-art scene with overlapping semi-transparent sprites and a glowing sun. It checks integer scaling, width adaptation and the bilinear fallback while resizing, compares linear and sRGB-encoded blending side by side, and draws values above 1.0 for HDR. A candidate for golden-image tests later. After spike 6.
- **Save toy:** an idle counter that saves on `Checkpoint`, used to try to break saving: closing the window, `kill -9`, closing the tab, backgrounding a phone browser. It tests lifecycle and atomic saves end to end. Alongside spike 4.
- **Load thrasher:** loading is the expected design pain point, so this cart hammers load jobs: many jobs in flight at once, the same path read repeatedly (no caching), jobs dropped mid-load, nested loaders, missing, truncated and corrupt files, and very large images. It watches frame times for hitches (especially on web, where decoding happens on the main thread), error reporting, cancellation, and memory (process resident size is enough at first). Its web measurements feed the loading guidance, and it grows as loading does: KTX2 and Basis, then glTF with mesh normalisation. After spike 6.

**Small test carts:**

- **Breakout:** a fast ball against thin bricks tests the `dt` clamp directly (does the ball tunnel at the maximum `dt`?), swept collision, and particles for the sprite batcher, plus sound effects. After spikes 1, 2 and 4, with sound effects added after spike 7.
- **Rhythm tapper:** hitting a button on the beat is the harshest test of audio-visual sync: Kira's clock against frame time, input latency, and whether web timing (Firefox's 1 ms timer) is good enough. After spike 7.
- **PS1 corridor flythrough, with audio:** a camera moving down a textured corridor, with no gameplay. It covers the depth target, the unlit and vertex-coloured shaders, and custom WGSL for affine warping, vertex snapping and fog. Audio rides along: spatial emitters placed down the corridor (dripping, hum) for panning and distance falloff, a music bed, and a toggle that tweens a muffled low-pass bus. After Breakout and spike 7.

Larger test games will be decided later.

## Still to evaluate

Check the current state of each option before recommending it.

- **Collision:** parry is the likely choice, for colliders and queries only (shape casts, including nonlinear time-of-impact). My background is 2D SAT and CCD, plus acceleration structures.
  - My 2D CCD approach raycasts against the Minkowski sum implicitly: cast against each shape placed at the other's vertices and keep the minimum entry and maximum exit, which is exact in 2D. In 3D, edge-edge faces of the Minkowski sum aren't produced by vertex placement, which is what GJK/EPA handles through support functions. I'll be learning GJK, so explain it from the foundations when we get there.
  - Parry uses glam through `glamx`. The last `glamx` checked (0.1.3) depended on glam 0.30, while Kira pins 0.34. Check `cargo tree -d` when parry goes in. If they differ: a conversion layer, two glam copies for a while, or an upstream bump in `glamx`.

## Open design questions

1. **Device-to-player assignment:** whether every connected device drives player 1 by default (so a single-player game works with whichever controller is picked up), with carts opting into one device per player for multiplayer. Related: on Android, where a gamepad is required, whether the "connect a controller" message comes from the cart (reading the connected-pad count) or from GEEB's overlay.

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
