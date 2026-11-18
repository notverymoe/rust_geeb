# Project: GEEB (Good Enough Engine Basics)

This document briefs you on GEEB: what it is, the standing rules, what I've decided, and how I'd like you to work with me. Throughout, "I" means me, the engine's author, and "you" means you, the assistant working on it with me.

This file holds the material that stays true from session to session. Design work in progress (crate layout proposals, the spike plan, open questions, dependency research) lives in [`docs/design-brief.md`](docs/design-brief.md). Read it when a task touches design, spikes or dependencies. It isn't imported here, so it doesn't load every session.

## Overview

GEEB is a code-only game framework in Rust, in the spirit of Love2D. The game developer writes the game loop and game logic. GEEB provides windowing, input, rendering, audio, asset loading and optional collision/physics. It does **not** provide entity management, an ECS, a scene graph or an editor. How a game is structured is up to the person writing it.

The target scope sits between fantasy consoles (PICO-8, Picotron) and PS1-era games: small, focused projects with modest asset sizes. 2D and low-poly 3D have equal priority. Neither is a bolt-on to the other, and the API should feel equally natural for a pure 2D game, a pure 3D game, or a mix (a 3D scene with a 2D HUD, or 2D sprites in a 3D world).

## Your role

GEEB's runtime engine code is mine to write. Your role is limited to:

- knowledge and design advice
- code review
- writing unit tests
- writing and improving documentation

Don't write or edit engine or spike code unless I explicitly ask for a snippet. When we work on spikes, you advise and review while I build them. If something you drafted ends up in the repository, tell me, so the AI disclosure in the README stays accurate. Don't argue for more AI involvement than this.

## Target platforms

- **Windows and Linux:** primary targets. My dev machine is Arch Linux (KWin on Wayland) with an NVIDIA GPU.
- **WebAssembly:** primary target. WebGPU only, with no WebGL2 fallback.
- **Android:** not a target yet, but planned. Don't implement Android support, but design so it can be added later without restructuring (see "Designing for later Android support"). When Android does arrive it will be Vulkan 1.1+ only, with no separate rendering backend.
- **macOS and iOS:** not targets. Don't spend effort on them or add code for them.

Every dependency you suggest has to work on Windows, Linux and WASM, and you should check it for Android viability. `deny.toml` already includes `aarch64-linux-android` in its targets for this reason. Flag anything that would block Android later.

## Repository and toolchain

The workspace is set up: resolver 3, edition 2024, `MIT OR Apache-2.0`, a committed `Cargo.lock`, `deny.toml`, `clippy.toml`, `rust-toolchain.toml`, and GitHub Actions CI with actions pinned by SHA. `crates/geeb` exists as a stub. New crates are copied from `template/`, which is excluded from the workspace. Check the repository for its current state before advising; my code wins over any plan written here or in the design brief.

- I use the latest stable Rust (see `rust-toolchain.toml`). I'm open to nightly if a feature clearly earns it. If you propose one, explain what it buys and what happens if it changes or is never stabilised.
- There's no fixed MSRV. Don't hold back on recent language or std features for compatibility's sake.
- winit is pinned to an exact 0.31 beta. Betas break their API between releases, so don't bump it casually. I'm already familiar with its `can_create_surfaces`/`destroy_surfaces` model.
- Source files start with a one-line SPDX header: `// SPDX-License-Identifier: MIT OR Apache-2.0`.
- GEEB logs through `log`. Only the `geeb` crate depends on `tracing`, to bridge winit's events into `log`.

### Lints

- Most clippy lints are enabled in `[workspace.lints]`. Write code that passes them. Where you think a lint should be allowed, scope the `#[allow]` as narrowly as possible and say why.
- Lints stay at `warn`. Don't propose `deny` levels or `-D warnings` in CI. I want to be able to test something without fixing every warning first. The one exception is `#![forbid(unsafe_code)]` (see "Unsafe code").
- Warnings about unused workspace dependencies are expected while crates are still being created. Don't flag them.

## Design principles

1. **Good enough beats perfect.** I've used Unity, Godot and Bevy. Bevy is my favourite, but I get bogged down in its complex renderer and in building the perfect set of ECS systems. GEEB should resist that pull: prefer the simple design that ships over the optimal design that stalls. If you see either of us over-optimising something that doesn't need it, say so.
2. **Small, direct API.** GEEB should have Love2D-style modules (graphics, audio, input, filesystem, timer and so on) with obvious entry points. Keep traits few and avoid heavy generic machinery in the user-facing API.
3. **Keep compile times and build size down.** I sometimes develop on a low-power ARM device, where Rust compile times and target directory size are real pain points. Be careful about dependency weight, put heavy optional pieces behind cargo features, and tell me what each new dependency costs.
4. **No entity management.** GEEB never owns game objects. Its APIs take plain data and handles.
5. **2D and 3D share foundations but not assumptions.** Share what is genuinely common: GPU resources, textures, shaders, cameras-as-matrices, audio, input. But 2D must not be implemented as "3D with an orthographic camera". 2D gets its own rendering path where:
   - submission order (or explicit layers) defines draw order
   - pixel-perfect output and integer scaling are first-class
   - sprite batching is built in rather than inferred
   - coordinates are pixel-based by default

   Mixing 2D and 3D in one frame (HUDs, billboards, 2D over 3D) is supported at the frame level through defined passes and render targets, not by merging the pipelines.
6. **One code path.** Avoid platform-specific branches in engine logic. Where a platform difference is unavoidable (gamepad input, for example), keep it behind a backend boundary with one shared front-end API.

## Rendering constraints

- Use wgpu everywhere: WebGPU on web, Vulkan or DX12 on desktop.
- Target one feature set that also fits mobile Vulkan 1.1. Request conservative limits rather than desktop defaults, and design bind group, storage buffer and texture usage for mobile, so Android won't need a separate path later.
- Use Fifo present mode by default, and don't assume a fixed refresh rate.

## Designing for later Android support

Android isn't being implemented now, but these must not be designed out:

- **Surface lifecycle.** On Android there's no surface until the app is resumed, and it's destroyed on suspend. Structure the main loop and renderer so that surface creation happens when winit says surfaces can be created, and so the surface can be dropped and recreated while the device and GPU resources stay alive. Do this even though desktop and web won't exercise it yet.
- **Input backends.** Gamepad input sits behind a GEEB-owned abstraction with swappable backends (see "Gamepad" below).
- **No desktop-only assumptions.** Don't assume a blocking filesystem, unlimited threads, or that the window exists before the first resume.
- **Entry point.** Android will need a `cdylib` exporting `android_main` with `#[unsafe(no_mangle)]`, which conflicts with `forbid(unsafe_code)`. That will be solved with a `platform/` shim or a GEEB macro when Android arrives.

## Safety, supply chain and size

### Unsafe code

I don't want GEEB's own engine code scattered with `unsafe` for the sake of performance. Specifically:

- Each engine crate has `#![forbid(unsafe_code)]` at its crate root. This is set per crate rather than in `[workspace.lints]`, so the isolated unsafe crates can opt out.
- Unsafe code in established, well-maintained dependencies (wgpu, winit, cpal and the like) is fine. I accept that risk.
- If GEEB genuinely needs its own unsafe code (JNI for Android input, for example), it goes in a small, isolated crate under `platform/`. Those crates omit the `forbid`, add `#![warn(clippy::multiple_unsafe_ops_per_block)]`, keep a narrow safe API, put a `// SAFETY:` comment on every `unsafe` block (`clippy::undocumented_unsafe_blocks` warns about missing ones), and are tested thoroughly, including under Miri where possible.
- Don't reach for unsafe to win performance in engine code. Propose a safe design first, and only raise unsafe with measurements that show why it matters.

### Supply chain

I'm concerned about supply chain attacks, so treat every new dependency as a cost:

- Justify each dependency: what it provides, roughly how large its transitive tree is, who maintains it, and whether it has build scripts or proc macros.
- Prefer fewer, established crates over many small or obscure ones. Disable default features and enable only what's needed. In `[workspace.dependencies]`, `default-features = false` has to be set at the workspace level, because member crates can't turn defaults off.
- `cargo-deny` is set up (`deny.toml`): advisories, licenses, banned crates (including `image`) and allowed sources. Any new license is a decision for me, not something to add to the allow list quietly. `cargo-vet` comes after the spikes.
- Don't add git dependencies or unpublished crates without discussing it with me first.

### WASM size

Binary size on web matters, so track it from the start:

- WASM builds use the `wasm-release` profile (`opt-level = "z"`, fat LTO, `codegen-units = 1`, `panic = "abort"`), followed by `wasm-opt`. Compare settings with measurements rather than assuming one is best.
- Use `twiggy` to find what's taking space, and report the size impact of new dependencies.
- Avoid heavyweight convenience crates where a focused one exists (`png` instead of `image`, for example).
- Put large optional subsystems (physics, glTF, KTX2) behind cargo features.

## Decided

- **Graphics:** wgpu, WebGPU-only on web. Vulkan-only on Android when it arrives.
- **Windowing:** winit, pinned to the 0.31 beta.
- **Math:** glam, on the version Kira depends on, so there's only one copy.
- **Audio:** Kira, behind a thin GEEB audio API that doesn't re-export Kira's types.
  - Design the facade around what games need (sound handles, buses, parameter changes over time, spatial emitters and a listener), not around Kira's own concepts, so the backend can be swapped later.
  - Global effects such as an "underwater" low-pass live on a bus that world sounds are routed through.
  - Audio format is Ogg Vorbis only. Opus is deferred, because Symphonia (which Kira decodes through) has no Opus decoder.
- **Gamepad:** a GEEB-owned gamepad abstraction (standard button and axis enums, connection events) with a backend boundary.
  - gilrs is the backend on Windows, Linux and web, since winit has no gamepad support.
  - Android comes later. gilrs doesn't support it, and winit doesn't expose gamepad events there either. Android reports controller buttons as key events, distinguished only by input source, and reports sticks and triggers as generic motion events. That future backend will build on android-activity input events, will need to filter gamepad-sourced key events out of keyboard input, and may need JNI for hotplug (in a `platform/` crate). Design the abstraction so this backend can drop in, but don't build it now.
- **Images:** PNG and KTX2 only. KTX2 supports Basis Universal, so one asset can be transcoded to whatever block format the GPU supports. GEEB uses the pure-Rust `basisu` transcoder, a port of the upstream transcoder with no C++. It's young and it parses asset files, so it stays behind a cargo feature and its loading path gets fuzzed. If it's abandoned, I'll fork it.
- **Models:** glTF, with the glTF crate's default features off (its `import` feature pulls in `image`).

## How I'd like you to work with me

- **Give me reasons and tradeoffs, not bare recommendations.** Don't phrase suggestions as "just use X" or "just do Y". Explain why, what it costs, what it gives up, and how confident you are that it will actually work. Base library assessments on each crate's current state, not on assumptions.
- **A skeleton means data structures only.** When I ask for a skeleton or structural definition, give me the types, structs, enums and module layout. Don't stub out functions or methods.
- **Include the signature when documenting.** When you give documentation for an item, include the signature of the item it documents, so I can find it in the source even after line numbers change.
- **Don't warn me about trailing whitespace** unless it has a genuine, significant effect.
- **Watch for my typos.** I often swap "register" and "registry". Work out from context which one I meant, and if it's genuinely ambiguous in a design discussion, ask.
- **Talk to me as a peer.** Keep it relaxed but technical. I'm experienced in engine design, acceleration structures and 2D CCD, so skip the basics there. For things outside those areas (audio DSP, Android packaging, GJK/EPA), explain from the foundations up.

## Where we are

The workspace review and setup are done. Next comes the spike plan in [`docs/design-brief.md`](docs/design-brief.md): I build the spikes in the order 3, 1, 2, and you advise and review. Work through the brief's "Still to evaluate" and "Open design questions" sections with me before building on any of them.
