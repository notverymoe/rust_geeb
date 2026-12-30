# GEEB docs

GEEB is a code-only game framework in Rust, in the spirit of Love2D. It's being built to one demo game, Blackout.

**Start here:** [target.md](target.md) for what's being built, [milestones/overview.md](milestones/overview.md) for the plan, and [design/principles.md](design/principles.md) for how GEEB is shaped.

**Current:** B4, saves ([overview.md](milestones/overview.md)), not started. What's left of a milestone is tracked in `todo.md` on the working branch; it's left out of merges.

**Source of truth, in order:** the code, `design/`, `milestones/`, `apis/` and `notes/`. `CLAUDE.md` holds the working rules.

## Terms

- **Cart:** a game written against GEEB, implementing the `Cart` trait.
- **Tick and draw:** a tick advances the game; a draw renders its current state. A **fallback tick** keeps the game running when no redraws arrive (a minimised window, a hidden tab).
- **Framebuffer:** the image carts render into, in linear light: a fixed 640×360 by default, or sized with the window. GEEB scales it onto the window.
- **Paper white:** how bright framebuffer 1.0 shows, where UI and SDR content land. **Headroom:** how much brighter than paper white the display goes (1.0 on SDR).
- **scRGB and PQ:** the two HDR surface encodings. scRGB is linear 16-bit float, GEEB's first choice; PQ (HDR10) is 10-bit, for drivers without scRGB.
- **Add-on:** an optional crate outside the engine, such as sprites or glTF ([crates.md](crates.md)).
- **Checkpoint:** the event where carts save, sent before the game might be closed or killed.
- **B0–B12:** the milestones, each defined by what Blackout can do afterwards. **S1–S4:** the shmup's, after Blackout.

## Map

- [target.md](target.md): Blackout, the demo cart GEEB is built to.
- [crates.md](crates.md): workspace layout and crate kinds.
- [carts.md](carts.md): the carts, built and planned.
- **`design/`:** what's decided, by area, terse, with reasons. Areas not decided stay open.
  - [principles.md](design/principles.md): positioning, design principles and standing decisions.
  - [loop.md](design/loop.md): the cart trait, ticks and draws, `dt`, events, errors.
  - [rendering.md](design/rendering.md): the framebuffer, the present, HDR, tonemapping.
  - [input.md](design/input.md): the controller and its modes, the event layers, the keyboard and mouse, edges, configuration.
  - [files.md](design/files.md): load jobs, the executor, the VFS and saves.
  - [textures.md](design/textures.md): the decode pipeline, format choice, channel packing, uploads over frames and streaming.
  - Still to come: `audio.md` (B9).
- **`milestones/`:** [overview.md](milestones/overview.md) has the order, what's done, what's later, and the files each milestone keeps.
- **`features/`:** feature requests for after the MVP, one per feature set, each written to be filed as a GitHub issue: [local multiplayer](features/local-multiplayer.md), [input shaping](features/input-shaping.md), [layout overrides](features/layout-overrides.md), [the gamepad tester](features/gamepad-tester.md), [player preferences](features/player-preferences.md), [`--help`](features/help.md), [save export and import](features/save-transfer.md).
- **`apis/`:** one file per library: pins, API facts, hazards.
- **`notes/`:** research on platforms and techniques.

Every `apis/` and `notes/` file says when it was checked.

## APIs

[wgpu](apis/wgpu.md), [winit](apis/winit.md), [kira](apis/kira.md) (with cpal), [gilrs](apis/gilrs.md), [png](apis/png.md), [async-task](apis/async-task.md) (with async-executor, futures-lite and rayon), [basisu](apis/basisu.md) (with ktx2), [gltf](apis/gltf.md), [parry](apis/parry.md), [other crates](apis/other-crates.md).

## Notes

- **Platforms:** [web](notes/web.md), [android](notes/android.md), [hdr](notes/hdr.md), [device loss](notes/device-loss.md), [adapters](notes/adapters.md), [GPU features](notes/gpu-features.md), [build](notes/build.md), [distribution](notes/distribution.md).
- **Techniques:** [tonemapping](notes/tonemapping.md), [retro rendering](notes/retro-rendering.md), [shadow volumes](notes/shadow-volumes.md), [asset tooling](notes/asset-tooling.md), [hitch compensation](notes/hitch-compensation.md) (deferred).
