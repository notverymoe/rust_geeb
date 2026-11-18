# GEEB design brief

This is GEEB's working design document: proposals, the spike plan, open questions and dependency research. It changes as the design does. The standing rules live in [`CLAUDE.md`](../CLAUDE.md). Where the two disagree, `CLAUDE.md` wins on rules and the repository wins on what's actually built.

As in `CLAUDE.md`, "I" means me, the engine's author, and "you" means the assistant working with me.

## Design proposals

These were discussed on 2026-11-18. I've agreed to them in principle, but they're defaults to build on, not settled law. When my code deviates from them, we'll discuss it then, and the code wins.

### Crate boundaries

**Rule:** split into a separate crate only where that isolates a heavy dependency or a cargo feature. Everything else is a module.

| Crate | Role | Notes |
|---|---|---|
| `crates/geeb` | Facade: main loop, winit glue (in a `platform` module), re-exports | The only crate that depends on winit and `tracing` |
| `crates/geeb_render` | wgpu only | Takes a `SurfaceTarget`; no winit. Modules: `gpu`, `present`, `resource`, `d2`, `d3`, `frame`, `text` |
| `crates/geeb_audio` | Kira facade | Kira types are never re-exported |
| `crates/geeb_input` | GEEB-owned `Key` enum; gamepad front end and backends | No winit |
| `crates/geeb_assets` | Pure decoders from bytes to CPU data | Has its own `PixelFormat` enum (no wgpu), so it can be fuzzed in isolation |
| `platform/*` | Isolated unsafe crates, such as a future `geeb_android_jni` | Omit `forbid(unsafe_code)` |
| `geeb_collide` | Later | |

Planned features on `geeb`: `audio` (default), `ktx2`, `gltf`, and later `collide`.

### Lifecycle state

This comes from spike 3, and it's the part of that spike worth keeping.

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

The GPU and the surface are separate fields because their lifetimes are independent. "GPU request pending while suspended" is a real state that has to be handled. Async results arrive through an `EventLoopProxy` user event on every platform. Only the way the future is driven differs: `pollster` on native, `spawn_local` on web.

### Gamepad

- `GamepadId(u32)`.
- A positional `Button` enum.
- An `Axis` enum, with triggers as `0..=1` axes, since Android reports triggers as motion.
- The backend boundary is a single `GamepadEvent` enum (`Connected`, `Disconnected`, `Button`, `Axis`). Front-end state is derived only from those events.

### Audio facade

- `Voice`, `Bus` and `Emitter` handles over a generational `Handle { index, generation }`.
- `Tween { duration, easing }` for parameter changes over time.
- `mint` is used only internally, to convert glam values for Kira.

### I/O

This ties into open questions 2 and 3.

- **No async runtime** (no tokio, smol or async-fs). The only truly async source is web fetch, which the browser drives through `spawn_local`.
- **Source erasure** is a closed enum, resolved once from a virtual path:

  ```rust
  enum Source {
      Embedded,
      File,  // native
      Fetch, // web
      // Apk, later
  }
  ```

- **Completions** go through a `std::sync::mpsc` queue plus a proxy wake-up, and the frame loop drains the queue each tick.
- **Save data:** native uses the per-user data directory, resolved by hand from the XDG and `APPDATA` environment variables. Web uses `localStorage` with base64, and OPFS only if that turns out to be needed.
- **Native asset paths** resolve relative to `current_exe`, not the working directory.
- **Loading model:** the proposal leans towards a preload phase (an async fetch hidden in the engine, followed by synchronous game-facing loads). I haven't decided.
- **Rejected crates:** `wgame-fs`, `async_file`, `wasm_lite_std`, `tokio-fs-ext`, `vfs` and `opfs`, for being too young, pulling in tokio, or lacking APK support.

### Entry points

- `geeb` stays a library, and the game crate owns `fn main()`.
- wasm-bindgen runs a binary's `main` as the start function, so `main` is the same on native and web.
- `geeb`'s run function uses `run_app` on native and `spawn_app` on web.
- Android will later need a `cdylib` exporting `android_main` with `#[unsafe(no_mangle)]`, which the `unsafe_code` lint flags. That will become a `platform/` shim or a GEEB macro; we'll decide when Android arrives.

## Spike plan

I write the spikes. You advise, review and write unit tests. Spikes are time-boxed, throwaway experiments: what we keep is the answer, not the code.

- **Location:** `spikes/*` as workspace members (add `"spikes/*"` to `members` when the first one starts), so they share the lockfile and deny config. Anything that goes through the GEEB API belongs in `crates/geeb/examples/` instead.
- **Order:** 3, then 1, then 2. Spike 3 builds the WASM pipeline and the size baseline. Spike 1 reuses its winit shell for the user gesture that browsers require before audio. Spike 2 is headless and can run alongside the others.
- **Tools:** `cargo-deny`, `wasm-bindgen-cli` (exactly matching the `wasm-bindgen` crate version), binaryen's `wasm-opt`, and `twiggy`.

### Spike 3: main loop and surface lifecycle

**Question:** can one code path survive the surface being destroyed and recreated, with the device and resources staying alive, and with async GPU setup on web?

**Dependencies:** wgpu (no defaults; `std`, `wgsl`, `vulkan`, `dx12`, `webgpu`), winit (exact beta pin), `pollster` (native only), and `wasm-bindgen`, `wasm-bindgen-futures` and `web-sys` (web only). The `tracing` bridge goes in at the same time as winit.

**Done when:**

- A debug key destroys and recreates the surface, both normally and while the device request is still pending (using an artificial delay).
- A texture uploaded before the recreation is drawn again afterwards.
- It works on native and web.
- Fifo frame times are logged.
- A lost or outdated surface is reconfigured, a timeout skips the frame, and a zero-size window is never configured.
- There's a WASM size table comparing `opt-level` `s` and `z`, fat and thin LTO, and `wasm-opt -Os` and `-Oz`, each measured raw, gzipped and brotli-compressed, plus `twiggy top`. Also measure the effect of `log`'s `release_max_level_warn` and of nightly `panic_immediate_abort` (measure only; don't adopt).

**Limits:** request the WebGPU spec defaults and log the adapter's real limits. Tuning for Android is a later exercise against data from vulkan.gpuinfo.org.

This spike touches open question 1 (main loop shape) but doesn't decide it.

### Spike 1: Kira on the web

**Question:** does audio work in the browser, and do autoplay rules or main-thread audio constrain the API design?

**Dependencies:** kira (no defaults; `cpal`, `ogg`, `vorbis`). That pulls in cpal, Symphonia, glam, mint and `pastey` (a proc macro). Linux needs the alsa-lib headers.

**Done when:**

- Audio plays after the first click. Find out whether the manager can be created before the gesture and resumed, or must be deferred. If it must be deferred, the GEEB API has to queue commands until audio is ready.
- A bus with a low-pass filter (the underwater case), a tweened parameter, and a moving spatial emitter with a listener all work on web.
- Sounds load from in-memory bytes.
- The frame-stall threshold for audio dropouts is measured (for example, a 50 ms hitch every N frames).
- The WASM size increase over spike 3 is recorded.

**Decision point:** if cpal's main-thread web backend drops out badly, the alternative is an AudioWorklet backend. That needs WASM threads, which means nightly `-Zbuild-std` plus COOP/COEP headers. That's my decision to make; don't adopt it silently.

### Spike 2: `basisu` on WASM

**Question:** does it produce correct output in the browser at an acceptable size, and does it survive malicious input?

**Dependencies:** `basisu` (exact pin; no defaults; `std`, `zstd`, which pulls in `ruzstd`). Dev-only: `wasm-bindgen-test`.

**Done when:**

- WASM output is byte-for-byte identical to native golden files. The corpus is generated with the upstream basisu CLI or `toktx`, and covers ETC1S and UASTC, with and without Zstd, with mipmaps, and with sizes that aren't multiples of 4. Target formats: RGBA32, BC7, ETC2 and ASTC 4x4.
- Size is measured for RGBA32 only against all formats, to see whether LTO strips the unused transcoders.
- The amount of `unsafe` in `basisu` is counted.
- A `cargo-fuzz` target (bytes, then parse, then transcode the smallest mip to RGBA32) has run for some hours. It lives in `fuzz/`, excluded from the workspace, and runs with `cargo +nightly fuzz`. Look for panics, huge allocations from declared dimensions (GEEB needs its own size caps), and hangs. Run Miri on tiny images if unsafe code is found.

**Format preference order to prototype:** BC7, then ASTC, then ETC2, then RGBA8. GPU upload waits until spike 3 is done.

## Still to evaluate

Check the current state of each option before recommending it.

- **Collision and physics.** A first-party collision and query module is the likely direction. My background is 2D SAT and CCD, plus acceleration structures.
  - My 2D CCD approach raycasts against the Minkowski sum implicitly: I cast against each shape placed at the other's vertices and keep the minimum entry and maximum exit. That's exact in 2D.
  - In 3D, edge-edge faces of the Minkowski sum aren't produced by vertex placement, so 3D will use GJK/EPA with support maps. It's the same idea, queried through support functions instead of explicit faces. I'll be learning GJK, so explain it from the foundations when we get there.
  - Options to compare:
    - first-party: SAT and implicit Minkowski casts in 2D; GJK/EPA shape casts in 3D; a broadphase
    - parry on its own (collision queries only, no dynamics) as a stopgap for 3D
    - Rapier as an optional feature for full rigid-body dynamics
  - Weigh compile time, WASM size and compatibility with glam.

## Open design questions

Raise these with me before building on them:

1. The shape of the main loop: Love2D-style callbacks as a trait or as closures; fixed or variable timestep. It has to accommodate surface destruction and recreation.
2. The asset loading model, given that web has no blocking filesystem: async everywhere, or a preload phase.
3. Save data and a virtual filesystem across platforms.
4. The approach to text and font rendering.
5. How 2D and 3D passes compose within a frame.

## Dependency notes

A snapshot from 2026-11-18. Versions move, so re-verify before relying on any of this.

### Pins and why

- **winit `=0.31.0-beta.4`:** betas break their API from one to the next. Its backends are split into `winit-*` crates. `raw-window-handle` 0.6 is always on, so there's no `rwh_06` feature.
- **basisu `=0.1.0`:** one release (2026-07-18), one commit, a solo maintainer. It has no required dependencies and parses `.ktx2` itself. It claims byte-exact conformance with the C++ reference, and it isn't fuzzed upstream.
- **pollster `=1.0.1`:** 1.0.2 was published on 2026-11-17 and is too new to trust yet. Relax the pin to `"1.0"` once it has aged.
- **wasm-bindgen `=0.2.130`:** `wasm-bindgen-cli` must match it exactly. The wasm-bindgen family of crates releases together.

### Feature gotchas

- **gltf 1.4.1:** its default `import` feature pulls in `image`, which `deny.toml` bans. Use no defaults, plus `utils` and `names`. `gltf-json` brings in serde and serde_json derives.
- **kira 0.12.6:** its defaults include `cpal-realtime-dbus`. It hard-depends on glam 0.34 and mint. `cpal` is an implicit feature.
- **gilrs 0.11.2:** with no defaults, it needs `wgi` or `xinput` on Windows. On Linux it probably needs the libudev headers.
- **wgpu 30.0.2:** its defaults include `gles` and `metal`, neither of which GEEB wants. wgpu logs through `log`.
- **winit:** logs through `tracing` with default features off (since 0.30), so there's no proc macro. That's why the `geeb` crate bridges it into `log`.

### Gaps

- Symphonia (and therefore Kira) has no Opus decoder, so audio is Vorbis only for now. Third-party pure-Rust Opus decoders exist if that changes.

### Cargo 1.100 lints

Cargo 1.100 (2026-11-12) stabilised `[lints.cargo]`, with these at `warn` by default:

- `unused_dependencies` and `unused_workspace_dependencies` (no per-dependency exemption)
- `missing_lints_inheritance`
- `unused_workspace_package_fields`

So the `geeb` crate's `tracing` bridge needs `use tracing as _;` (not yet verified to satisfy the lint), and platform-only dependencies should go in target-specific tables. Unused workspace dependency warnings are expected until each crate adopts its dependencies.

### CI

`actions/checkout` v7.0.1 is pinned by SHA `3d3c42e5aac5ba805825da76410c181273ba90b1`. That SHA came via a summariser, so verify it against the upstream tag.