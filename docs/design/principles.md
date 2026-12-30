# Principles and standing decisions

**Status:** standing; these apply throughout.

## Positioning

GEEB is closer to Love2D than to PICO-8. Input and the filesystem are deliberately simplified, but rendering isn't locked down: carts get close access to wgpu, compute and storage buffers included.

It's also deliberately less approachable than Love2D, aimed at experienced Rust developers. Anything beyond the utilities goes through raw wgpu, and loading is async Rust. In exchange, carts get rendering they can compose freely, and a typed language with real tooling.

Besides games, it suits graphics demos in the demoscene spirit: a cart that exists to show off its rendering, shared as a link that runs in the browser. The rendering is the point, not music visualisation. Blackout still sets the order of work ([target.md](../target.md)), but cheap wins for demos are taken when they come up.

## Principles

1. **Good enough beats perfect.** Prefer the simple design that ships over the optimal one that stalls.
2. **Small, direct API.** Love2D-style modules (graphics, audio, input, filesystem, timer) with obvious entry points. Few traits, and no heavy generic machinery in the user-facing API.
3. **Keep compile times and build size down.** Heavy optional pieces are add-on crates, not part of the engine.
4. **No entity management.** GEEB never owns game objects. Its APIs take plain data and handles.
5. **2D and 3D share foundations, not assumptions.** Share what's genuinely common (GPU resources, textures, shaders, cameras as matrices, audio, input), but 2D isn't "3D with an orthographic camera": pixel coordinates by default, and pixel-perfect output and integer scaling come first.
6. **Utilities, not composition.** GEEB's utilities record into passes the cart owns. The cart decides order, targets and passes, including how 2D and 3D mix. GEEB's only fixed pieces are the virtual framebuffer and the final present.
7. **Minimal defaults.** No built-in PBR, shadows, skyboxes or anything else every cart then has to code around.
8. **One code path.** No platform branches in engine logic. Unavoidable differences (gamepads, say) sit behind a backend boundary with one front-end API.

## Standing decisions

- **Graphics:** wgpu, re-exported as `geeb::wgpu`, so carts use the matching version; wgpu majors are GEEB breaking changes. Carts get the device, queue and encoders directly, with no GEEB abstraction over wgpu. The WebGPU default limits, everywhere. Fifo, and never assume a refresh rate.
- **No native-only GPU features:** a wgpu feature, format or limit that doesn't work on web is left out, not kept as an optional native extra. That means WebGPU has it and wgpu's web backend maps it. So 16-bit normalised formats and ASTC HDR are out. HDR output (B5, B6) is the planned exception.
- **Vulkan is the only native backend,** Android included: no DX12, and no DXC to ship. Machines without a working Vulkan driver get a startup error.
- **Windowing:** winit, pinned to an exact 0.31 beta.
- **Math:** glam, on the version Kira depends on, so there's one copy.
- **3D coordinates are right-handed, y up,** like glTF and Bevy: x right, and cameras look down −z. Models face +z, as glTF authors them, with no turn on load. glTF meshes load untouched, with wgpu's default counter-clockwise front faces. glam's `_rh` builders fit (`perspective_rh`, `look_to_rh`), and their depth runs 0 to 1 like wgpu's. Under glam's rotations, a positive angle about y turns a camera (or anything facing −z) left, and one about x tilts it up; the view matrix is the inverse of that rotation. 2D keeps pixel coordinates, y down.
- **Audio:** Kira, behind a thin GEEB API that never re-exports Kira's types, designed around what games need, so the backend could be swapped. Ogg Vorbis only (Symphonia has no Opus decoder).
- **Input:** one fixed controller, fed equally by pads, keyboard and mouse; carts read the controller and never define actions. Designed at B1 ([input.md](input.md)).
- **Assets:** async load jobs producing CPU data; carts upload in any callback ([files.md](files.md)).
- **Images:** an add-on, `geeb-textures`, with each format behind its own feature, and PNG, WebP and KTX2, Basis included, on by default ([textures.md](textures.md)). KTX2's loading path has been run over randomly damaged files ([basisu.md](../apis/basisu.md)).
- **Threading:** carts are single-threaded from their own point of view, but may thread their own work.
- **Packaging:** a single executable, with assets in adjacent folders.
- **Out of scope:** hot reloading (it creates state that can't be reasoned about), and an editor or fantasy-console layer (a separate future project).
