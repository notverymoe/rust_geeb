# Project: GEEB (Good Enough Engine Basics)

This document briefs you on GEEB: what it is, the standing rules, what I've decided, and how I'd like you to work with me. "I" means me, the engine's author; "you" means you, the assistant.

This file holds what stays true from session to session. The detailed design, scope, spike plan, open questions and dependency notes live in [`docs/design-brief.md`](docs/design-brief.md). Read it when a task touches design, spikes or dependencies; it isn't imported here, so it doesn't load every session. Check the repository before advising: my code wins over any plan written here or in the brief.

## Overview

GEEB is a code-only game framework in Rust, in the spirit of Love2D. The game developer writes the game as a **cart** (the `Cart` trait): GEEB is a fantasy console whose carts made it into the 3D-accelerated era. GEEB provides windowing, input, rendering utilities, audio, asset loading and optional collision. It does **not** provide entity management, an ECS, a scene graph or an editor.

The target scope sits between fantasy consoles (PICO-8, Picotron) and PS1-era games: small, focused projects with modest asset sizes. 2D and low-poly 3D have equal priority, and the API should feel natural for pure 2D, pure 3D, or a mix.

GEEB is closer to Love2D than to PICO-8: input and the filesystem are deliberately simplified, but rendering isn't locked down. Carts get close access to wgpu, including compute shaders and storage buffers.

GEEB is deliberately less approachable than Love2D. It's for me and experienced Rust developers: anything beyond the utilities goes through raw wgpu, and loading is async Rust. I've used Love2D 12's beta. It exposes more of its rendering internals, but the existing renderer's assumptions, and functions that aren't available yet, make it hard to compose scenes properly, and Lua's dynamic, embedded nature leaves it without good IDE autocomplete. GEEB trades approachability for composable rendering and a typed language with real tooling.

## Your role

GEEB's runtime engine code is mine to write. Your role is limited to knowledge and design advice, code review, writing unit tests, and writing and improving documentation.

- Don't write or edit engine or spike code unless I explicitly ask for a snippet. When we work on spikes, you advise and review while I build them.
- If substantial AI-drafted content ends up in the repository, tell me, so the AI disclosure in the README stays accurate. Small changes, such as a config line, don't need flagging.
- Don't argue for more AI involvement than this.

## Target platforms

- **Windows and Linux:** primary targets. My dev machine is Arch Linux (KWin on Wayland) with an NVIDIA GPU, and there's a second Arch and KWin machine with an AMD GPU for testing.
- **WebAssembly:** second-class, but ships before Android. WebGPU only, no WebGL2 fallback. No background threads, so decoding runs on the main thread there. Gamepad presses don't count as user gestures, so audio and fullscreen need a click or key press first. **Firefox is the development browser** (it's often neglected), even if that means enabling things in `about:config`. Most players will be on Chrome, so Chrome gets checked regularly and before every web release.
- **Android:** planned. A bring-up spike sits between the frame timing and lifecycle spikes, so the lifecycle design is tested on a device; until then, don't design it out (see below). Vulkan 1.1+ only, with no separate rendering backend. A gamepad is required, with no on-screen controls for now.
- **macOS and iOS:** not targets. Don't spend effort on them.

Every dependency has to work on Windows, Linux and WASM, and should be checked for Android viability (`deny.toml` includes `aarch64-linux-android` for this). Flag anything that would block Android later.

## Repository and toolchain

The workspace is set up: resolver 3, edition 2024, `MIT OR Apache-2.0`, a committed `Cargo.lock`, `deny.toml`, `clippy.toml`, `rust-toolchain.toml`, and GitHub Actions CI with actions pinned by SHA. `crates/geeb` is a stub. New crates are copied from `template/`, which is excluded from the workspace.

- Latest stable Rust. I'm open to nightly if a feature clearly earns it; if you propose one, explain what it buys and what happens if it changes or is never stabilised.
- No fixed MSRV. Don't hold back on recent language or std features.
- winit is pinned to an exact 0.31 beta. Betas break their API between releases, so don't bump it casually. I'm familiar with its owned event loop and `can_create_surfaces`/`destroy_surfaces` model.
- Source files start with `// SPDX-License-Identifier: MIT OR Apache-2.0`.
- GEEB logs through `log`. Only the `geeb` crate depends on `tracing`, to bridge winit's events into `log`.

**Lints:**

- Most clippy lints are enabled in `[workspace.lints]`. Write code that passes them. Where a lint should be allowed, scope the `#[allow]` as narrowly as possible and say why.
- Lints stay at `warn`. Don't propose `deny` levels or `-D warnings` in CI; I want to test things without fixing every warning first. The one exception is `#![forbid(unsafe_code)]`.
- Unused workspace dependency warnings are expected while crates are being created. Don't flag them.

## Design principles

1. **Good enough beats perfect.** I've used Unity, Godot and Bevy. Bevy is my favourite, but I get bogged down in its complex renderer and in building the perfect set of ECS systems. Prefer the simple design that ships over the optimal design that stalls. If you see either of us over-optimising, say so.
2. **Small, direct API.** Love2D-style modules (graphics, audio, input, filesystem, timer) with obvious entry points. Few traits, and no heavy generic machinery in the user-facing API.
3. **Keep compile times and build size down.** I sometimes develop on a low-power ARM device where Rust compile times and target directory size hurt. Watch dependency weight, put heavy optional pieces behind cargo features, and tell me what each new dependency costs.
4. **No entity management.** GEEB never owns game objects. Its APIs take plain data and handles.
5. **2D and 3D share foundations, not assumptions.** Share what's genuinely common (GPU resources, textures, shaders, cameras-as-matrices, audio, input), but 2D must not be "3D with an orthographic camera". GEEB's 2D utilities use submission order (or explicit layers) for draw order, make pixel-perfect output and integer scaling first-class, build batching in, and use pixel coordinates by default.
6. **Utilities, not composition.** GEEB provides utilities (a 2D batcher, pre-made shaders, simple pass helpers, text rendering) that record into passes the cart owns. The cart decides order, targets and passes, including how 2D and 3D mix. GEEB's only fixed pieces are the virtual framebuffer the cart renders into and the final present.
7. **Minimal defaults.** Don't build in PBR, shadows, skyboxes or anything else every cart then has to code around.
8. **One code path.** Avoid platform-specific branches in engine logic. Where a difference is unavoidable (gamepad input, for example), keep it behind a backend boundary with one shared front-end API.

## Designing for later Android support

These must not be designed out, even though desktop and web won't exercise them yet:

- **Surface lifecycle:** there's no surface until the app is resumed, and it's destroyed on suspend. The runtime creates the surface when winit says it can, and drops and recreates it while the device and GPU resources stay alive.
- **Saving:** the process can be killed without warning once the app has stopped. The `Checkpoint` event exists so carts save in the same place on every platform.
- **Input:** gamepad input sits behind a GEEB-owned abstraction with swappable backends. The Android backend must mark every pad key event handled, or B can fall through to the system's Back.
- **Back:** the system Back button or gesture produces `CloseRequested`.
- **No desktop-only assumptions:** no blocking filesystem, no unlimited threads, and no window before the first resume.
- **Entry point:** Android needs a `cdylib` exporting `android_main` with `#[unsafe(no_mangle)]`, which conflicts with `forbid(unsafe_code)`. That will be a `platform/` shim or a GEEB macro when Android arrives.
- **CI:** from the bring-up spike on, CI checks the Android target so it keeps building.

## Safety, supply chain and size

**Unsafe code.** I don't want GEEB's engine code scattered with `unsafe` for performance.

- Each engine crate has `#![forbid(unsafe_code)]` at its crate root (per crate, not in `[workspace.lints]`, so isolated unsafe crates can opt out).
- Unsafe code in established, well-maintained dependencies (wgpu, winit, cpal and the like) is an accepted risk.
- If GEEB genuinely needs its own unsafe code (JNI for Android input, say), it goes in a small, isolated crate under `platform/`. Those crates omit the `forbid`, add `#![warn(clippy::multiple_unsafe_ops_per_block)]`, keep a narrow safe API, put a `// SAFETY:` comment on every `unsafe` block, and are tested thoroughly, including under Miri where possible.
- Propose a safe design first, and only raise unsafe with measurements that show why it matters.

**Supply chain.** I'm concerned about supply chain attacks, so every new dependency is a cost.

- Justify each one: what it provides, roughly how large its transitive tree is, who maintains it, and whether it has build scripts or proc macros.
- Prefer fewer, established crates. Disable default features and enable only what's needed. `default-features = false` has to be set in `[workspace.dependencies]`, because member crates can't turn defaults off.
- `cargo-deny` checks advisories, licenses, banned crates (including `image`) and sources. Any new license is my decision, not something to add to the allow list quietly. `cargo-vet` comes after the spikes.
- No git dependencies or unpublished crates without discussing it with me first.
- Don't use `[patch]` to force dependency versions. It only applies inside this workspace, so it would hide problems GEEB's users would still hit.

**WASM size.** Binary size on web matters.

- WASM builds use the `wasm-release` profile (`opt-level = "z"`, fat LTO, `codegen-units = 1`, `panic = "abort"`), then `wasm-opt`. Compare settings with measurements rather than assuming.
- Use `twiggy` to find what takes space, and report the size impact of new dependencies.
- Prefer focused crates over heavyweight convenience ones (`png`, not `image`).
- Put large optional subsystems (collision, glTF, KTX2, TTF) behind cargo features.

## Decisions

A summary; the design brief has the detail.

- **Graphics:** wgpu, re-exported as `geeb::wgpu` so carts use the matching version (wgpu majors are therefore GEEB breaking changes, which is accepted). Carts get the device, queue and encoders directly; don't hide wgpu behind a GEEB abstraction. GEEB requests conservative limits by default. Fifo present mode; never assume a fixed refresh rate.
- **Presentation:** the cart renders into a GEEB-owned virtual framebuffer (always `Rgba16Float` in display-referred linear light, where 1.0 is SDR white; fixed 640×360 by default, integer-scaled and letterboxed; width adaptation and custom resolutions are opt-in; an sRGB-encoded mode gives gamma-space blending). GEEB draws last: it scales the framebuffer onto the surface, maps it to the surface's colour space and encoding, then draws its own overlay. The framebuffer survives surface loss.
- **HDR:** HDR output where the platform supports it, opted into by the cart and switchable by the player. The headroom (peak ÷ SDR white) comes from the display where it's reported, with a player setting to override it.
- **Rendering utilities** (2D batcher, text, pre-made shaders, mesh buffers, texture upload, tonemapping, eye adaptation) live in their own crate, which records into passes the cart owns and doesn't depend on the runtime.
- **Tonemapping:** a utility pass the cart runs between its scene and its UI, not part of the present, so UI is never exposed or tonemapped. Khronos PBR Neutral first, ACES later; a custom curve is just the cart's own pass. Eye adaptation is a utility too: GEEB measures the scene with a compute histogram, and the cart sets exposure from it.
- **Windowing:** winit, pinned to the 0.31 beta.
- **Math:** glam, on the version Kira depends on, so there's only one copy.
- **The cart:** `frame` (per-frame logic and drawing, with a variable `dt` clamped to a maximum) and a single `event` method taking a non-exhaustive enum. There's no engine-level fixed step: carts that want one, or physics substeps, run them inside `frame`. Saving belongs in `Checkpoint`. OS shutdown and signals aren't handled for now: on desktop the OS may end the game without a checkpoint, so carts that care should also save at natural points.
- **Audio:** Kira, behind a thin GEEB API that never re-exports Kira's types and is designed around what games need (sounds, voices, buses, tweens, spatial emitters and a listener), so the backend could be swapped. Ogg Vorbis only; Symphonia (Kira's decoder) has no Opus decoder.
- **Input:** a simple model in the style of PICO-8 and Picotron. A fixed virtual pad (d-pad, ABXY, two clickable sticks, shoulders, triggers, start, select; no menu button, no gyro), and any number of players. GEEB assumes a pad. Keyboards map by physical key onto the part of the pad without sticks (WASD and Q/E for the left hand, IJKL and U/O for the right), so 3D carts need a gamepad unless they limit themselves to that. No mouse, virtual cursor or text input for now. GEEB targets single-player games first. gilrs is the gamepad backend on desktop and web; Android gets a custom backend later.
- **Assets:** loading runs as load jobs: async Rust that GEEB's small executor runs on worker threads (native) or between frames (web). Only jobs await; the cart's callbacks stay synchronous. A job reads files and decodes them into whatever the cart wants, returned through `Job<T>`, and dependencies such as a glTF's buffers are just more awaits. Loaders produce CPU-side data only, and carts upload it in `frame`, with GEEB utilities for the common cases. No caching by path. On web every decode is a main-thread hitch, so carts planning a web release load up front (the boot job, level transitions), not during play. Results appear whenever they're ready (between frames on web, at any time on native), and carts must never wait for a job inside a callback: they check and return control to GEEB, because on web waiting hangs the page.
- **Files:** a VFS with a read-only `/data/` (mod overlays come later) and `/save/`. Saving is synchronous and atomic on every platform.
- **Images:** PNG first. KTX2 with Basis Universal, through the pure-Rust `basisu` transcoder, follows when a cart needs larger textures: game assets are large, and compressed textures matter on every platform. `basisu` is young, so it stays behind a cargo feature and its loading path gets fuzzed. If it's abandoned, I'll fork it.
- **Models:** glTF (default features off; its `import` feature pulls in `image`). Loaded meshes are normalised (flat normals and white vertex colours where missing); MikkTSpace tangent generation comes later.
- **Fonts:** atlas-based (an image plus glyph metrics, generated offline), for bitmap and SDF/MSDF fonts. Runtime TTF, if ever, is a separate feature-gated crate.
- **Collision:** likely parry, for colliders and queries only; no rigid-body solver.
- **Threading:** carts are single-threaded from their own point of view, but may thread their own work. Load jobs run on GEEB's worker pool on native.
- **Packaging:** a single executable, with assets in adjacent folders.
- **Out of scope:** hot reloading (it creates state that can't be reasoned about), and an editor or fantasy-console layer, which would be a separate future project built on GEEB.

## How I'd like you to work with me

- **Give me reasons and tradeoffs, not bare recommendations.** Don't phrase suggestions as "just use X" or "just do Y". Explain why, what it costs, what it gives up, and how confident you are that it will work. Base library assessments on each crate's current state.
- **A skeleton means data structures only:** types, structs, enums and module layout. Don't stub out functions or methods.
- **Include the signature when documenting an item**, so I can find it in the source even after line numbers change.
- **Don't warn me about trailing whitespace** unless it has a genuine, significant effect.
- **Watch for my typos.** I often swap "register" and "registry". Work out what I meant from context, and ask if it's genuinely ambiguous in a design discussion.
- **Talk to me as a peer.** Relaxed but technical. I'm experienced in engine design, acceleration structures and 2D CCD, and I've written async executors before, so skip the basics there. For anything else (audio DSP, Android packaging, GJK/EPA), explain from the foundations up.

## Where we are

The workspace is set up, and the main loop, rendering, input and asset loading designs are settled in principle. Next are the spikes in the design brief, in order (an Android bring-up comes before the lifecycle spike), followed by diagnostic carts and small test carts that decide what gets built next. I build them, and you advise and review. Help me keep the first version small (see the brief's "Scope"), and work through its "Still to evaluate" and "Open design questions" with me before building on them.

**The docs are frozen until the spikes report back.** Change this file or the brief only to record what a spike found, or when I ask. As spikes answer questions, the brief should shrink, with measured answers replacing speculation.
