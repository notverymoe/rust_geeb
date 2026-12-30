# shadows_hybrid

Stencil shadow volumes for convex brushes, each volume built where it's cheapest, with deferred shading, and trash piles that cast by marching a distance field instead. It's the design the shadow-volume experiments point to ([notes](../../docs/notes/shadow-volumes.md)):

- **Still volumes,** a still brush's for a still light, are convex hulls clipped to the light's box, built on the CPU once at load and kept. Each still brush has a job that builds its own, and the lamps come on once they're all done, since a light without its volumes would shine through walls.
- **Moving volumes,** every mover's for every light and every brush's for a moving light, are extruded by a compute shader every frame, so moving costs the CPU nothing but a write.
- **Shading is deferred:** surfaces are drawn once into a G-buffer, and each light is shaded from it under its own stencil count, through its box, adding up in a 4-byte BT.2020 target. Lights whose boxes are hidden are skipped.
- **Trash piles** are smooth heaps the player takes apart and adds to. Each pixel's shadow from them is found by marching each pile's field, baked into a 3D texture, toward the light.

Run it with `cargo run -p shadows_hybrid`, or on the web with `scripts/web/serve.sh shadows_hybrid`. `SHADOWS_SCENE=piles` shows the trash piles, and `SHADOWS_SCENE=mall` a mall of 48 lamps. Web has no environment, so set it while building there: `SHADOWS_SCENE=mall scripts/web/serve.sh shadows_hybrid`.

New to it? The [guide](guide.md) walks through the design in the order the code reads. It builds on the [shadows](../shadows/README.md) cart and its [guide](../shadows/guide.md), which teach stencil shadow volumes from scratch.

It requires two WebGPU features: `timestamp-query`, to time its passes, and `rg11b10ufloat-renderable`, for the lights' accumulation. A device without either is a fatal error.

## Controls

GEEB's default layout, keyboard and mouse first, then pad. Holding Tab, or Select, gives a button its second action. The cart logs this table at startup (`src/controls.rs`), and [shadows](../shadows/README.md) shares the layout, less the flashlight and the trash balls.

| Action | Keyboard and mouse | Pad |
| --- | --- | --- |
| Look | Mouse | Right stick |
| Fly along the view, strafe | WASD | Left stick |
| Sink, rise | Q, E | Left, right shoulder |
| Boost | Left Shift | Left stick click |
| Slow turning and flying, held | Right mouse button, or Z | Left trigger, as far as pulled |
| Speed up, down | 1 and 3 | D-pad up, down |
| Next, previous viewpoint | 2, 4 | D-pad right, left |
| Flashlight on and off | F | Top face button |
| Strike lightning | Tab and F | Select and top face button |
| Pause the moving light and the movers | Space | Bottom face button |
| Pick up a trash ball, or let it go | R | Left face button |
| Cycle debug views | C | Right face button |
| Log the frame time and GPU time per pass | Backquote | Start |
| Log the camera pose, for `SHADOWS_CAMERA` | V, or middle mouse button | Right stick click |
| Capture the framebuffer and the surface | Left mouse button, or X | Right trigger |

Click the window to grab the pointer. Each scene's viewpoints are set up to show one behaviour each. A picked-up ball is held ahead of the view; let go, it falls straight down onto the floor or a pile, and joins that pile, or starts one of its own.

## Environment

Read once at startup (`src/settings.rs`).

| Variable | Values | |
| --- | --- | --- |
| `SHADOWS_SCENE` | `room`, `mall`, `piles` | The scene: the test room by default. |
| `SHADOWS_SIZING` | `fixed`, or a render scale | GEEB's fixed 640×360, or the window's size times the scale; the window's size without it. A scale above 1 supersamples. |
| `SHADOWS_EDGES` | anything | Draws the edge overlay: every brush polygon's sides, with a break at every corner, the T-junction step's included. |
| `SHADOWS_FLASHLIGHT` | anything | Starts with the flashlight on. |
| `SHADOWS_PILE_RES` | `full`, `half` | Finds pile shadows at full resolution, or at half, upsampled by nearest depth. |
| `SHADOWS_PILE_VIEW` | `steps`, `classes`, `capped` | Shows the pile test's march in place of the lit scene: its steps as a heat ramp; how each pixel was decided, dark outside every pile's bounds, yellow marched, magenta out of steps; or only the pixels out of steps. Views add up over lights. Only at full resolution. |
| `SHADOWS_PILE_REBAKE` | anything | Bakes every pile's field every frame, to time it. |
| `SHADOWS_UPLOAD` | a number of KiB | How fast the materials are uploaded, a second, for watching them sharpen: 1000 takes about 11 seconds. Without it, that's 480 MiB, or 120 on web. |

Natively, two tools take over from the controls and exit when done (`src/tools/`):

- **Frame capture,** `SHADOWS_CAPTURE` set to anything: each viewpoint saved as a 960×540 PNG into `GEEB_CAPTURE_DIR`, or `captures`. `SHADOWS_VIEWPOINTS` picks them, numbered from 1 and separated by commas; `SHADOWS_CAMERA` captures a pose the pose control logged, alone unless `SHADOWS_VIEWPOINTS` is set too; `SHADOWS_VIEW` is `volumes` or `counts` for a debug view; `SHADOWS_ADVANCE` moves the moving light and the movers on that many seconds first; `SHADOWS_STRIKE` holds the lightning that many seconds into a strike.
- **Benchmarking,** `SHADOWS_BENCH` set to seconds per viewpoint: each viewpoint held, after a 2 s warm-up, and its frame times and GPU time per pass logged. `SHADOWS_BENCH_SIZE` sets the framebuffer, as `WIDTHxHEIGHT`, 3840×2160 by default; `SHADOWS_VIEWPOINTS` picks viewpoints as for capture.

## Debug views

C cycles through them:

1. **Off:** the lit scene.
2. **Volumes:** every light's volumes added over the scene with no depth test, green where counted z-pass and red z-fail, the still and the moving alike. Brightness is how many volume faces cover a pixel: what counting them costs in fill.
3. **Counts:** each light's stencil count as a heatmap, in place of its light. A point every light reaches reads zero; a stripe or speck that differs from its surroundings is a volume that's open, doubled, or losing a depth tie.

## Layout

`src/main.rs` holds the crate's overview; every module opens with what it's for and how it works.

| Module | |
| --- | --- |
| `cart` | What GEEB calls: the level build (`level.rs`), each tick, each frame (`draw.rs`), picking up and dropping balls (`trash.rs`). |
| `controls`, `settings` | The buttons, logged at startup, and the environment. |
| `scenes` | The test room, the mall, the piles room, and the movers. |
| `geometry` | Convex hulls given by planes, and the surfaces drawn from them: faces, T-junctions closed, UVs. |
| `lights` | Point lights in boxes; the lightning, the moving light and the flashlight. |
| `volumes` | The still volumes, built on the CPU (`still.rs`) by jobs (`build.rs`), and the moving ones, extruded on the GPU (`extrude/`), with tests that run the compute shader and read its volumes back. |
| `piles` | A pile's sheet field (`pile.rs`), its mesh by surface nets (`mesh.rs`), and the balls (`ball.rs`). |
| `renderer` | Everything on the GPU: buffers, the frame's passes, targets, pipelines, occlusion culling, the piles' baked fields, the material and pass timing; the shaders are `scene.wgsl` and `deferred.wgsl`. |
| `camera` | The fly camera, its projection and its near-plane pyramid. |
| `tools` | Frame capture and benchmarking, natively. |

Surfaces wear one of four materials from [ambientCG](https://ambientcg.com/) (CC0), each a layer of the two texture arrays in `data/` (1024², about 9 MB together): carpet (Carpet003) on floors, brick (Bricks059) on walls and columns, wood (WoodFloor043) on the rest, and rubber (Rubber001) on the piles and balls. `Scene::layer` picks by a brush's shape, and each vertex carries its layer. The [shadows](../shadows/README.md) cart's `make-textures.py` makes the files, and they're streamed: a job for each hands over the levels up to 512², then loads the largest, while they're uploaded over several frames.

## Measured

On the development machine's NVIDIA GPU, at 3840×2160 ([notes](../../docs/notes/shadow-volumes.md), with the tables, the trash piles' rejected approaches included):

- **Counting volumes is 55–70% of GPU time** in the mall, once shading goes through each light's box. That cut shading from 2.7–7.7 ms to 0.8–1.3 ms, with identical images.
- **Occlusion culling** is native only, as wgpu doesn't support its queries on web yet. It saves only the hidden lights' counting, up to 1.6 ms where half the mall's lamps are hidden; the queries cost about 0.1 ms.
- **Moving everything on the GPU** made frames 0.9–1.3 ms shorter than rebuilding on the CPU, for 0.6 ms more counting, as moving volumes aren't clipped to the light's box.
- **Trash pile shadows** take shading from 0.5–0.8 ms to 2.6–3.6 ms with three lights reaching four piles; baking a changed pile's field costs about 0.35 ms. At half resolution, before the step cap rose from 48 to 128, they took 2.2–2.5 ms, mask included, against 2.4–3.3 at full.
