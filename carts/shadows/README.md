# shadows

Stencil shadow volumes for convex brushes, the technique Doom 3 shipped, with a fly camera. Brushes are plane sets, as a TrenchBroom map gives them. Doom 3 extruded each caster's silhouette to infinity; here each brush's shadow from a bounded point light is built as another plane set instead, so it's a closed convex hull clipped to the light's box.

World space is right-handed and Z-up, like TrenchBroom and Blender, so map coordinates need only a scale. Depth follows wgpu's 0..1 range with reversed Z and an infinite far plane.

Run it with `cargo run -p shadows`. It opens a window and renders into GEEB's framebuffer. On web (`scripts/web/serve.sh shadows`) it runs in Firefox and Chrome, with periodic hitches in Chrome.

New to shadow volumes? Start with the [guide](guide.md): how counting and the volumes work, why each robustness rule exists, the side tilt in depth, what's still unsolved, and a tour of the viewpoints with changes to try.

## Controls

GEEB's default layout, keyboard and mouse first, then pad. Holding Tab, or Select, gives a button its second action. The cart logs this table at startup (`controls.rs`). [shadows_hybrid](../shadows_hybrid/README.md) shares the layout; its flashlight and trash piles are the rows this cart leaves out.

| Action | Keyboard and mouse | Pad |
| --- | --- | --- |
| Look | Mouse | Right stick |
| Fly along the view, strafe | WASD | Left stick |
| Sink, rise | Q, E | Left, right shoulder |
| Boost | Left Shift | Left stick click |
| Slow turning and flying, held | Right mouse button, or Z | Left trigger, as far as pulled |
| Speed up, down | 1 and 3 | D-pad up, down |
| Next, previous viewpoint | 2, 4 | D-pad right, left |
| Strike lightning | Tab and F | Select and top face button |
| Pause the moving light and the movers | Space | Bottom face button |
| Cycle debug views | C | Right face button |
| Log the frame time | Backquote | Start |
| Log the camera pose, for `SHADOWS_CAMERA` | V, or middle mouse button | Right stick click |
| Capture the framebuffer and the surface | Left mouse button, or X | Right trigger |

What's set once a run comes from the environment:

- `SHADOWS_SCENE`: `room`, the default, or `mall` (below).
- `SHADOWS_EDGES`: set to anything, draws the edge overlay (below).
- `SHADOWS_SIZING`: the framebuffer sizing (below).
- `SHADOWS_UPLOAD`: how many KiB of the material are uploaded a second, for watching it sharpen: 1000 takes about 11 seconds. Without it, that's 480 MiB, or 120 on web. On the web, it's what it was set to for the build.
- Capture and benchmarking take their own (below).

Click the window to grab the pointer. The viewpoints are the room's six original cameras, then the window, the door, the lift and the seam between two flush slabs, each set up to show one behaviour (`scene.rs`).

## Debug views

C cycles three views:

1. **Off:** the lit scene.
2. **Volumes:** every light's shadow volumes added over the lit scene, with no depth test. Green volumes are counted with z-pass, red with z-fail, so walking into a shadow tints the whole screen red: the volume around the eye switches to z-fail, and its faces surround the eye. Brightness is how many volume faces cover a pixel, which is roughly what counting costs in fill.
3. **Counts:** each light's stencil count as a heatmap, in place of its light. Stencil can't be read, only compared, so a fullscreen triangle is drawn once per count from 1 to 8, passing where the count is at least that, and each pass adds a step of brightness. The lights' counts add up, so a point every light reaches should read zero, and each light it's shadowed from adds at least one; a count that differs from its surroundings for no such reason marks a volume that's open or double-counted.

## Lightning

A very bright, distant light outside the back wall, shining into the room through a barred window. The bars are 6 cm thick, a pixel or two wide from across the room, so their shadows test thin casters. The horizontal bar passes through the vertical ones, so their volumes overlap.

It strikes every 6 to 14 seconds, or on Tab and F, with three quick pulses that fade over about half a second. Its volumes never change, so only its colour is written, and only while a flash fades. Between flashes its colour is zero and the cart skips it. Its falloff reach is set well past its box, so that it still lights the far side of the room, about a tenth as brightly as the floor by the window.

## Framebuffer sizing

The cart runs with a window-sized framebuffer at render scale 1, the display's own resolution, unless `SHADOWS_SIZING` asks for another: a render scale, such as `0.5` or `2`, or `fixed`, GEEB's default 640×360 fixed framebuffer. A window-sized framebuffer is the window's size times the scale, with the window's aspect, bilinearly filtered onto the surface; it follows resizes. Each one replaces the framebuffer, and the cart rebuilds its own targets on `FramebufferReconfigured`.

Backquote logs the average frame time every 2 seconds, until pressed again, with the shadow-volume triangles drawn per frame: split into z-pass and z-fail, and the moving light's share. The average is GEEB's, over the last second. Where the device has `timestamp-query`, an optional feature the cart asks for, it also logs the GPU's time: the base pass, every light's counting and shading together (one pass does both, so they can't be timed apart), the overlays and the MSAA resolve (`gpu_timer.rs`). Fill is what volumes really cost, which that shows; triangles track the volumes' size and number.

## Frame capture

Natively, the cart can render viewpoints into PNG files and exit, for checking the render without a person at the screen (`capture.rs`, through GEEB's frame capture). Setting `SHADOWS_CAPTURE` to anything turns it on, and GEEB writes the files into `GEEB_CAPTURE_DIR`, or `captures` in the working directory, numbering a name that's already there. It runs with a fixed 960×540 framebuffer, so captures from any machine can be compared. Further variables pick the viewpoints, a camera pose as the pose key logs it, a debug view, how far to move the moving light and movers on, and a moment of a lightning strike to hold; the module docs list them. The window still has to be on screen, since frames are only drawn when the surface is.

The capture is the framebuffer encoded to sRGB, as the present encodes it, so it shows nothing of scaling or frame pacing.

## Benchmarking

Natively, `SHADOWS_BENCH=<seconds>` holds each viewpoint for that long after a 2-second warm-up, logs its average and slowest frame, then exits (`bench.rs`). It runs at a fixed framebuffer, 3840×2160 unless `SHADOWS_BENCH_SIZE` gives another as `WIDTHxHEIGHT`, and `SHADOWS_VIEWPOINTS` picks the viewpoints as for capture. The moving light and the movers keep moving, and the lightning stays dark. Frame times come from the cart's own draws, not GEEB's average, which only covers the last second. They include waiting on the present, so compare at a size where the GPU is the bottleneck. Where the device can time the GPU, its own time is logged too, which doesn't include that wait.

## The mall

`SHADOWS_SCENE=mall` swaps the room for a scene of many lamps (`mall.rs`), here and in [shadows_hybrid](../shadows_hybrid/README.md): an abandoned mall's hall, four storeys around a void under an open skylight frame, with walkways in front of six shops a side a storey. Each shop's empty display has a lamp behind it, 48 in all, throwing light out across the hall. Railings give 360 balusters, among about 690 brushes. The lightning flashes down through the skylight frame, and the moving light is a patrol lamp on the ground floor. It has six viewpoints of its own, and no movers. `room`, the default, is the scene described everywhere else in this README.

Its lamps' boxes end exactly at their ceilings and the shops' back walls, which exposed a bug every cart had: interpolating a position from vertices lying on a box's boundary lands a hair either side of it, and the light dropped out in specks. Every light now reaches a centimetre past its box (`BOX_SLACK` in `scene.wgsl`).

## The enclosure

Six slabs close the scene in, ceiling and floor included (`enclosure` in `scene.rs`), around every brush, light and viewpoint, the lightning and the lift's viewpoint included. They receive light and cast nothing: every light is inside them, so their shadows would fall outside, and casting would cost each light a cap the size of the walls. A test checks that everything stays inside.

They're there for measuring. Without them most of the screen was void, cleared to infinite depth, and shadow volume fragments over it had nothing to fail the depth test against, so none were rejected early. That measured how far volumes spill into empty space, which an enclosed level never shows.

## Movers

Two brushes slide back and forth, holding at each end (`movers.rs`). Whenever one moves, its surfaces are rewritten into its own range of the surface buffer, and its volume is rebuilt for every light into its own slot, sized by `max_volume_vertices`. Movers skip the T-junction step: their edges slide past their neighbours' corners, so there is nothing fixed to insert.

- **The door** is a pocket door in a partition across the room's west end, as thick as the partition, sliding into the wall north of the doorway. A corridor light west of the partition lies exactly in the plane y = 1 where the closed door meets the north jamb, as grid snapping makes likely. Neither touching face is then lit, so both volumes have a side plane through the same edge, and a receiver point on that plane is a depth tie for both. The side tilt makes them overlap instead, and a test checks the overlap. With `SIDE_TILT` at 0, a 960×540 capture shows a lit pixel on that line (see the seam, below).
- **The lift** rises from the floor beside the canopy until it sits flush with it, its underside 2 mm over the fixture light: the hugged-face case, on a mover.

## The moving light

A stress test. Its box holds the whole scene, cut only to the light's own reach, so every tick it moves, the volumes of the 70 to 78 brushes in it, movers included, are rebuilt and each is written into its own slot of the volume buffer: one queue write per volume, never a whole-buffer upload. Static lights' slots fit their volumes exactly; the moving light's slots are sized by a bound on any volume its brush can cast (`max_volume_vertices`), and a test checks the bound along the whole path. It circles under the canopy and around the cubes, near enough to the wall to light the bricks.

Every 2 seconds it logs the average time a rebuild took, from the first volume built to the last write queued. On the development machine that's about 1.1 ms in release and 2.4 ms in the dev profile.

## Reading order

1. `src/hull.rs`: plane sets to polygons, welded vertices and shared edges.
2. `src/shadow.rs`: one brush's shadow volume for one light.
3. `src/surface.rs`: brush faces as drawable surfaces, the level build's output: polygons, then triangles with normals and UVs.
4. `src/tjunction.rs`: the level build step that closes T-junction cracks.
5. `src/texture.rs`: planar UVs, fixed per face corner before welding. `src/material.rs`: the carpet every surface wears, loaded in a job and uploaded over several frames.
6. `src/main.rs`: the cart: level build, then the frame, step by step. It reads as the algorithm alone.
7. `src/camera.rs`: the fly camera, its projection and its near-plane pyramid.
8. `src/moving.rs`: the moving light and its rebuild cost. `src/lightning.rs`: the lightning's flashes. `src/movers.rs`: the door and the lift. `src/capture.rs` and `src/bench.rs`: frame capture and benchmarking. `src/controls.rs`: the controls, as logged.
9. `src/renderer.rs`: the wgpu side, with each object's important options documented. Notes marked "wgpu:" are choices the API forces. `src/gpu_timer.rs`: how long its passes take on the GPU.
10. `src/scene.wgsl`: shaders.
11. `src/scene.rs`: the test scene. Each piece is there to show one behaviour. `src/mall.rs`: the mall, for many lamps.

## The algorithm

**Shadow volume of a convex brush** (`shadow.rs`). For a point light, a face is lit if the light is in front of its plane. The shadow is the region that is:

- behind every lit face (the front cap), taken through its welded corners, as it's drawn,
- inside one plane through the light and each silhouette edge, the edges between a lit and an unlit face (the sides), each turned slightly outward about its edge,
- inside the light's box (the back cap).

All three are half-spaces, so the volume is their intersection, built by the same code that builds brushes. It's closed, which z-fail needs, and never reaches infinity. Welding nearly coincident planes can open it, so the planes are chosen with care (below). A test checks every volume from every still light, and from 2,000 points along the moving light's path. Between those, about 20 in a million are still open, where a sliver thinner than the weld distance collapses.

**The level build** (`main.rs`, once at load):

1. Every brush face becomes a polygon (`surface::brush_faces`).
2. Corners of neighbouring brushes are inserted along polygon edges (`tjunction::insert_corners`).
3. Polygons become triangles with normals, UVs and the edge overlay's weights (`SurfaceMesh::new`).
4. Each light's shadow volumes are built, one per brush in its box, and each is written into its own slot of one buffer. Only the moving light's are rebuilt afterwards, and each mover's as it moves.

**The frame** (`main.rs`):

1. Base pass: draw every surface once, laying down depth and ambient.
2. For each light, inside the screen rectangle its box covers:
   1. Count volumes into stencil. Z-pass counts volume faces in front of the visible surface: cheap, but wrong if the eye is inside a volume or the near plane cuts one. Volumes touching the camera's near-plane pyramid (a bounds test, then a SAT test) use z-fail instead, which counts faces behind the surface. Both add into the same count. Each volume's front cap and the rest are draws of their own ranges, with depth biases of their own (below), so neither split costs uploads.
   2. Add the light into the frame where the count is zero, depth `Equal` against the base pass. The stencil test increments the count as it passes, so a sample two coplanar faces both reach, as hidden faces between bricks can on a shared edge, is lit once.

A float scratch target per light, added into the frame by a pass of its own, was dropped: at 4K it cost a target clear, an extra pass and a read and blend over the light's whole screen rectangle per light, and the moving light's covers the screen. Per-light post-processing would need it back.

## Robustness decisions

Each of these came from a bug, in the headless version this cart grew from or in the cart itself. The [guide](guide.md) explains each in depth.

- **No lit-face margin.** Classic extruded volumes ignore faces the light nearly touches, because they produce near-degenerate extrusions. Here the front cap and the light box keep the volume a well-conditioned slab even with the light 2 mm under a face, and a margin would stop that face casting at all: light leaked onto the column above the canopy.
- **Front cap not inset.** The cap is coplanar with the lit faces. Insetting it avoided the depth tie but dropped the shadow wherever a brush is thinner than the inset, leaving a gap at the thin end of the ramp. A depth bias on the caps' pipelines (`CAP_BIAS`) resolves the tie instead.
- **Reversed Z, infinite far plane.** With float depth, depth error is nearly uniform with distance, so volume faces lying on receivers stop flickering. See the depth format below.
- **Bias with a clamped slope term, unclamped for caps.** Without the slope term, distant floors seen at a grazing angle shadowed themselves through their own caps. Without the clamp, edge-on volume faces got wildly different offsets from tiny tilts, and lit specks appeared where two bricks' shadows met. With the clamp, caps drawn as different triangles from their faces (T-junction corners, caps clipped by the light's box) won scattered pixels of the brick wall's lit face at glancing angles. So caps lead each volume's triangles and are drawn with the same bias unclamped (`CAP_BIAS`): a ray reaching a cap meets its caster's surface there first, so a cap never needs to win a depth test, and any push back is safe.
- **Side planes turned outward by 1/1024 radians about their edge.** Neighbouring volumes overlap rather than meet on a shared plane, where a receiver point would be a depth tie for both. Overlap is free: stencil only asks whether the count is non-zero. It grows with distance past the edge, a millimetre at a metre. Even planes that match exactly need it (the seam, below), and a mover against the world, whose planes never match exactly, needs it more. The headless version pushed the planes out by 1/1024 instead, which moved the front cap's corners off the caster's vertices; on turned brushes the cap then tilted in front of the lit faces, and the wedge's whole ramp shadowed itself. Turning keeps each edge on its plane, so the corners stay put.
- **Turn limited on grazed faces.** A light grazing a lit face by less than the turn would have the turned plane cut that face away, leaving nearly coplanar side planes that meet at ill-conditioned corners off the caster. Each edge turns at most half the angle between its side plane and the lit face beside it.
- **Two ways to weld.** Faces compute shared corners separately, so corners are welded. Authored brushes snap to a 1/1024 grid, as an editor places them. Hulls built in the engine, shadow volumes among them, merge corners within `WELD_DISTANCE` (1e-4) and keep their float positions, since nothing they're built from lies on a grid. Movers are authored at rest and only translated, never rebuilt, so they don't wobble as they move. A test checks that every volume is closed, from every light, the moving light's path and the movers' travel, with the scene at the origin and kilometres from it.
- **Caps through drawn corners, anchored and fanned like surfaces.** Snapping moves authored corners up to half a step off the authored planes. A cap on the authored plane floated in front of the drawn face, and met side planes through the drawn corners off those corners, by the offset over the angle between them: 6 mm on the lift when it was found. So caps use the plane through the drawn corners, volume corners within four grid steps of a caster vertex become that vertex exactly, and volume faces fan from their centre like surfaces. Here the corners are already within a micrometre, as every face stays planar after snapping; a face the snap leaves non-planar, as it generally does one turned against every axis, needs the radius. A test checks that no volume corner lands near a caster vertex without being it, from every light, the moving light's path and the movers' travel.
- **Only coinciding planes merged** before building a hull, such as a light's box sharing a lit face's plane. Each copy would become a face, counted twice, and leak strips of light. Where a light lies in a face's plane, as the wall's light lies on a brick row boundary, every silhouette edge on that face once gave the same side plane; turned about different edges they now differ by about the turn, and merging them let the cap overhang its caster.
- **Side planes nearly in their lit face's plane dropped.** A light grazing a lit face leaves almost no turn, so the side plane on its edge is nearly the face's own, and the sliver between them welds shut and opens the volume. Both hold the edge, so only their normals are compared: comparing their distances from the origin too would make the test depend on where the caster is.
- **The turn's weak spot is the edge itself**, where the overlap shrinks to nothing. The seam viewpoint stands two thin slabs of different heights flush, with a light exactly in their shared plane, so the floor just behind them sees almost no overlap. With the turn, a 960×540 capture is clean. With no turn at all, it shows a dotted lit crack along the line where the two shadows meet: both volumes' side faces lie in exactly the same plane, but they're different triangles, so rounding settles their depth ties with the floor differently, pixel by pixel. Even the small overlap the turn gives right at the edge is enough.
- **Interpenetrating casters need nothing.** Each closed volume adds +1 and -1 independently, so overlaps just count higher.

## Depth format

The headless version used `Depth32FloatStencil8`, an optional feature. The cart doesn't ask for it ([rendering](../../docs/design/rendering.md)), and uses `Depth24PlusStencil8`, which every adapter has. Its depth is at least 24 bits, and the implementation picks the kind: 24-bit fixed point on some GPUs, 32-bit float on others (AMD's Vulkan drivers have no 24-bit depth-stencil format). With fixed point, reversed Z gives no benefit and depth error grows with the square of distance: a step is 0.2 mm at 17 m, 0.65 at 33, across the room, and 2 at 60, the mall's length. The side planes overlap by a millimetre a metre past an edge, so far shadow edges are the ones at risk. The bias's constant term is in units of the format's precision, so it pushes further with fixed point; the side faces' clamp is in depth units and is the same either way. Check distant shadow edges on both kinds of GPU.

## T-junctions: vertex insertion at level build

Where a brick's long edge has its neighbours' corners lying on it, those corners aren't its own vertices. After snapping to the rasterizer's subpixel grid they no longer lie exactly on the edge, and isolated pixels are covered by neither side. Shadow volumes are unaffected, because each one is closed on its own.

`tjunction.rs` runs once when the level loads. For every face edge it finds every brush corner lying strictly inside that edge (within `ON_EDGE`, 1/1024) and inserts it, at the corner's own position, so both sides of the seam share the exact same vertices. `surface.rs` then triangulates each polygon as a fan from its centre, the corners' average: a fan from a corner would produce zero-area triangles along any edge that gained collinear vertices.

Why this fix:

- **Shape is unchanged.** Inserted points already lie on the edge.
- **UVs are unchanged.** Valve 220 texturing is a planar projection per face, which runs evenly along an edge, so a new vertex takes the UV at its place between the edge's ends.
- **Shadow volumes are unchanged.** They're built from plane sets, not from these polygons. The extra corners do make a lit face's surface different triangles from its volume's cap, which the caps' own depth bias covers (robustness decisions, above).

Limits:

- **Static brushes only.** A moving brush (door, lift) slides its edges past its neighbours' corners, so there's nothing fixed to insert. Movers keep their cracks along moving seams and rely on overlap or MSAA there.
- **Brute force here.** Every edge is tested against every corner. A level would query the BVH for corners near each edge.

Measured in the headless version against the same wall built as one brush, the cracks inside the wall were gone. What remained was hidden faces between bricks winning the depth test exactly on a shared edge, which removing interior faces would clear, and single pixels on silhouettes where a different triangulation rounds differently.

Growing every face slightly in its own plane was tried and dropped: at each convex edge the grown face pokes past its neighbour, so hidden faces between bricks showed through, which was worse.

## UVs and the material

Surfaces carry UVs from a paraxial planar projection (`texture.rs`), the default a Valve 220 face gets before a mapper aligns it. Each face corner's UV is fixed once, from the corner as the brush's planes put it, before snapping moves it by up to half a grid step. The texture stays where the brush was authored, and differs from the drawn corners by no more than the snap moved them, under 0.7 mm (`welding_warps_textures_by_less_than_a_step`). It's taken in the brush's own frame: the world for a static brush, its rest place for a mover, so the door's and the lift's textures travel with them instead of sliding across them. Vertices inserted by the T-junction step take the UV at their place along the edge, and the texture runs unbroken across every brick of the wall.

Every surface wears one material, a carpet (Carpet003 from [ambientCG](https://ambientcg.com/), CC0), for a realistic shading load. Its colour and normal maps are in `data/`, 2048² Basis Universal (UASTC) with every mip level, about 10 MB together. `make-textures.py` makes them, and [shadows_hybrid](../shadows_hybrid/README.md)'s, from ambientCG's 2K PNG archives, with numpy, Pillow and the `basisu` tool. A job started with the cart loads them through `geeb-textures`, in whichever compressed format the device takes (`material.rs`), then a `TextureUploadQueue` sends a little of both every frame, smallest mip level first, so the carpet sharpens as it arrives. Until then, every surface wears the maps' average, and capture and benchmarking wait for all of it. If a map can't be loaded, that's logged and the average stays. A binary run by hand, rather than by Cargo, needs `GEEB_DATA_DIR` set to `data/`. In the mips, colour is averaged in linear light, and normals as vectors, renormalised. The normal map holds only x and y, a channel each at full quality, and the shader works z out. They're sampled trilinearly with 8× anisotropy. Lighting is Lambert on the bent normal; roughness, occlusion and displacement aren't used.

The vertex format carries no tangents. The projection fixes them: across a face, u grows along the world axis it keeps for u, slid along the dropped axis back onto the face's plane, and likewise v (`paraxial_frame` in `scene.wgsl`). The normal map is the DirectX-convention one, whose green points down the image, because WebGPU's v does too.

`CHECKERBOARD` in `renderer.rs` (off by default) modulates albedo by a low-contrast checkerboard. It reaches the shader as a WGSL `override` constant, so turning it off compiles the branch away. The checkerboard is box-filtered with screen-space derivatives, so distant floors fade to grey instead of shimmering.

The edge overlay (`SHADOWS_EDGES`) darkens every surface polygon's sides over the finished frame, so individual bricks are visible, with a break at every corner, including those the T-junction step inserted. It draws the surfaces again rather than lines (`fs_edges` in `scene.wgsl`). Each vertex carries a weight that is 0 along its triangle's polygon side and 1 at the fan's centre, and the weight divided by its change across a pixel gives the distance to the side in pixels, so the line keeps its width at any angle. The pass tests depth `Equal` against the base pass, as the light pass does, so a line is exactly as deep as its surface. Lines drawn over the surfaces were nudged toward the camera instead, and at a glancing angle, where depth changes by more than the nudge across one pixel, they broke into dashes.

## MSAA

`SAMPLE_COUNT` in `renderer.rs`: 1 by default, so raster artefacts stay visible; 4 enables it. With MSAA the frame is a multisampled target of the cart's own, resolved into GEEB's framebuffer once, by an empty pass at the end of the frame. A resolve covers the whole target whatever the pass drew, so resolving in every pass that writes the frame cost a full 4K read and write per light. Depth and stencil are per sample, so volumes count per sample and shadow edges are antialiased like geometry edges. The shader runs once per pixel, though, and a pixel's centre can lie past the edge of a triangle that only partly covers it: outside the scene, or outside the light's box, which masks the light off along the scene's boundary. So the world position is interpolated at the centroid of the covered samples instead (`centroid` in `scene.wgsl`), which always lies on the triangle.

Note for HDR: a hardware resolve averages linear HDR before tonemapping, which undoes antialiasing on high-contrast edges. A real renderer should resolve in a shader, weighting samples by `1 / (1 + luma)`.
