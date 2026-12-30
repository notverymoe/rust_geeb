# Learning the hybrid design from this cart

This guide walks through what this cart adds to plain stencil shadow volumes, in the order the code reads, and why each piece is there. It assumes the [shadows](../shadows/README.md) cart's [guide](../shadows/guide.md): counting volumes into the stencil, z-pass and z-fail, volumes as convex hulls clipped to a light's box, and the depth ties and welding that keep them watertight. Everything here builds on those.

New to GPU programming, or to some idea along the way? Each module's documentation introduces the ideas it uses from the ground up, and `src/main.rs` lists which module explains what: the GPU and wgpu, the depth and stencil buffers, compute shaders, deferred shading, distance fields and more.

The [README](README.md) is the reference: controls, environment variables, debug views and the module map. The [notes](../../docs/notes/shadow-volumes.md) hold the measurements behind each choice. Each module's own documentation says how it works in detail; this guide says how they fit.

## 1. The problem with one kind of volume

The `shadows` cart builds every volume on the CPU, as a convex hull: exact, clipped to the light's box, and cheap to count. But a hull takes real work to build, and when a light moves, every brush's volume for it has to be rebuilt. In the mall that's hundreds of hulls a frame for one moving light, and on the web, with no threads, it all lands on the main thread.

The classic alternative extrudes each caster's silhouette away from the light on the GPU, every frame. Building is then nearly free, but those volumes reach out to infinity, unclipped, and counting them costs more fill.

Most pairs of brush and light never change, though. A lamp and a wall stand still, so the wall's volume for the lamp is the same every frame. So the cart splits the pairs by what moves (`cart/level.rs`):

- **Still:** neither the brush nor the light moves. The volume is built on the CPU once, at load, as a clipped hull, and kept in a slot of its own in one vertex buffer, sized to fit it exactly.
- **Moving:** the brush is a mover, or the light is the moving light or the flashlight. The volume is extruded on the GPU every frame.

Both kinds count into the same stencil, in the same pass, so a pixel's count is the sum over every volume, however it was built. The [volumes](src/volumes/mod.rs) module says this in code: `still` and `extrude` side by side, and one `Counting` both use.

## 2. Extruding on the GPU

`volumes/extrude/extrude.wgsl` builds one brush's volume for one light per workgroup, for every pair at once in one dispatch. A workgroup whose pair is still, or whose brush lies outside the light's box, returns at once. The four steps are in `volumes/extrude/mod.rs`'s documentation. Four ideas carry them:

1. **Every invocation agrees on what's lit.** A face is lit when the light is in front of its plane by a margin of a few float steps. Each workgroup decides that once, into workgroup memory, behind a barrier. Every edge, side and cap then reads the same answer, so the volume is closed by construction, which z-fail needs.
2. **Far corners can be at infinity.** An unlit face's corners are pushed away from the light onto a plane past the light's box. Where that plane is nearly parallel to a corner's ray, the push would be enormous, so the corner becomes a direction instead: a homogeneous vertex with `w` = 0. The projection has an infinite far plane and reversed Z, so such a point rasterizes at depth 0, and the volume stays closed out to infinity.
3. **Each volume picks its own counting.** The CPU picks z-fail for a still volume if it touches the pyramid from the eye to the near plane. The GPU can't test a hull against a pyramid cheaply, so it tests the brush's bounding box against a region that's simpler and larger: the convex hull of the light, the eye and the near rectangle (`z_fail_region` in `volumes/still.rs`). A volume can only reach into the near pyramid if its caster lies between the light and the pyramid, which means inside that hull.
4. **Draws are filled in by the GPU.** Each light has four indirect draws: caps and sides, each for z-pass and z-fail. A workgroup reserves its indices in the right draw with one atomic add. The CPU never learns how many there are; the count pass draws whatever the compute pass left.

The moving volumes aren't clipped to the light's box, so they cost more fill than hulls would. Clipping on the GPU means cutting every face against the box and capping it: the CPU's construction ported to f32. That's left for when it's needed (see the notes).

Run `cargo test -p shadows_hybrid`, and `volumes/extrude/tests.rs` builds the room's volumes on a real device, reads them back, and checks each is closed and capped by its lit faces, as the CPU's are.

## 3. Deferred shading

The `shadows` cart shades forward: per light, it redraws every surface, samples the material again, and adds the light where the count is zero. This cart draws the surfaces once, into a G-buffer (`renderer/targets.rs`), and shades each light from it:

- **Depth,** 24 bits with 8 of stencil, reversed Z. The lighting rebuilds each pixel's world position from it, through the inverse of the camera's transform.
- **Albedo,** 8-bit sRGB.
- **The normal,** bent by the normal map, at 10 bits a component.
- **The geometric normal,** before the normal map, which only the trash piles' test reads (section 6).

The ambient term goes straight into the frame during the same pass. Then, per light, the count pass fills the stencil and the shading pass reads the G-buffer wherever the count is zero (`fs_shade` in `renderer/deferred.wgsl`).

The stencil still forces one pass per light, so what deferred saves is the redraw: geometry and material sampling once instead of once per light. With a normal-mapped material that's the difference, and it grows with the material's cost.

**Lights add up in a small target of their own** (`ACCUMULATION_FORMAT`). The frame is 8 bytes a pixel, and every light's blend reads and writes it. `Rg11b10Ufloat` is 4 bytes and holds HDR, but it can't hold negatives, and GEEB's frame stores wide gamut as negative BT.709 components. In linear BT.2020, every colour a display can show is non-negative, so each light is converted to BT.2020 on its way in, and the sum back to BT.709 once at the end (`fs_composite`). Sums are the same in any basis, so nothing is lost but the format's rounding.

There is no MSAA. Counting runs per sample, and a multisampled G-buffer multiplies memory and bandwidth. A render scale above 1 supersamples instead (`SHADOWS_SIZING`).

## 4. Shading through the light's box

A light can only light what's inside its box. Both passes are already scissored to the screen rectangle the box covers. But a rectangle around a box seen at an angle holds many pixels whose surfaces lie in front of the box, or beside it, where the shader runs only to multiply by zero.

So the shading pass draws the box itself, not a rectangle (`Frame::shade`):

- **From outside,** its front faces, with depth test `Greater`, reversed Z's "behind": only pixels whose surface lies behind a front face, so possibly inside the box, run the shader.
- **From inside or near it,** its back faces, with `LessEqual`: only pixels whose surface lies in front of a back face.

Each face covers a pixel at most once, so each pixel is lit at most once, whichever side the eye is on. The box is grown by 2 cm past the lighting's own 1 cm slack (the `shadows` guide's box section), so a ceiling lying on the box's boundary isn't a depth tie with the box's face.

**Occlusion culling** comes almost free with those boxes (`renderer/occlusion.rs`). After the G-buffer pass, every light's box is drawn against its depth under an occlusion query. A box no sample of passes is hidden behind the scene, so the light is skipped, counting and shading both. Results come back a frame or more later, so a light coming into view can appear that much late. A jump to another viewpoint forgets them all, so its first frame draws every light. On web nothing is culled, as wgpu doesn't support the queries there yet. A light the eye is within half a metre of is never queried: its box's near face could be cut by the near plane, and a hidden-looking box would be wrong.

## 5. The frame, in order

`cart/draw.rs` records the frame, and `renderer/frame.rs` holds each pass, documented in the same order:

1. Write what moved: the flashlight, carried with the camera, and the trash balls out of their piles.
2. Build the moving volumes: one compute dispatch.
3. The G-buffer pass.
4. Choose the lights: on, on screen, and not hidden at the last query. Split each one's still volumes into z-pass and z-fail against the near pyramid, as the `shadows` cart does. Query every light the eye isn't near.
5. Per light: count its volumes into a fresh stencil, still then moving, then shade it through its box.
6. Add the lights into the frame, then draw any debug view over everything.

`renderer/mod.rs` holds what lives on the GPU between frames, and every write that changes it, so the cart's side reads as the algorithm alone.

## 6. Trash piles

A pile is a heap of balls the player can take apart and add to, in the piles scene. Stencil shadows don't suit it. A volume needs a closed mesh's silhouette from each light, and a smooth heap's silhouette is long, curved, and changes with every landing. Splitting it into convex pieces would multiply the fill. So a pile casts another way: per pixel, the light shader asks whether the segment from the surface to the light passes through it.

### The shape

A pile is a sheet draped over its spheres (`piles/pile.rs`). Each sphere's solid is the sphere and the cone hanging from it, tangent to it, down to the pile's base, a little below its lowest sphere. So a pile has no overhangs, as a heap shouldn't. The surface is the zero set of a distance field:

1. **Each solid's exact distance.** A solid is convex, so that's the sphere's distance above the circle where the cone touches it, and the cone's below.
2. **A smooth minimum of the two nearest**, which fills the crease between neighbouring solids with a fillet about the blend radius `k` wide.
3. **A clip at the base,** so the skirt stops under whatever the pile rests on.

The field never overstates the distance to the surface, and changes by no more than the distance moved. Those two properties carry everything else: a march stepping by the field's value can't pass through the surface.

### Drawing it

The render mesh is surface nets over the same field (`piles/mesh.rs`): one vertex in each grid cell the surface crosses, at the average of where the cell's edges cross zero, and a quad around each grid edge that crosses. Its vertices lie near the surface rather than on it, so the mesh measures how far, `surface_eps`, at vertices, centroids and edge midpoints.

Piles have no authored texture coordinates, so the G-buffer pass projects the rubber along all three axes and blends the three by how squarely the surface faces each (`fs_gbuffer_triplanar` in `renderer/scene.wgsl`). Raising the weights to the fourth power keeps each seam a short crossfade. The normal map's tilts blend the same way and bend the surface's own normal, so the shading keeps its shape.

### Shadowing with it

The test marches the segment from the surface toward the light, through every pile in the light's list (`pile_test` in `renderer/deferred.wgsl`):

1. **Skip piles the segment misses.** A slab test against the pile's grown bounds.
2. **March from where it enters to where it leaves,** each step as long as the field there. A field under a millimetre is a hit: shadowed. A step that would reach past the end is clear: lit.

The field over every sphere is too costly per step, so each pile's field is **baked into a 3D texture** whenever the pile changes (`renderer/piles.rs`). Each pile has its own slot of one atlas, voxels fitted to its bounds but no finer than 3 cm, and the GPU bakes it at the start of the next frame, a slice a render pass. A step is then one trilinear fetch. Trilinear reads of a distance can overstate it over convex parts, which would shrink shadows, so each read is lessened by an eighth of a voxel and scaled by 0.9.

The march is **over-relaxed** (Keinert et al., "Enhanced Sphere Tracing"): it steps 1.3 times the field while the balls the field clears about consecutive points still overlap, and falls back to plain steps once they don't.

Three details keep it right:

- **Self-shadowing:** every lit point on a pile starts inside its own pile's surface, as far as the mesh's error goes. So each test starts twice `surface_eps` off the surface, plus half a voxel, along the geometric normal: the G-buffer's fourth target, not bent by the normal map.
- **The step cap:** a segment skimming a crease between two lobes sees a tiny field all along it and can run out of steps. Capped segments count as lit; counting them shadowed drew dark arcs across lit walls instead. 128 steps leaves almost none.
- **Lights inside piles:** a light inside a pile, or within 5 cm of it, would start every segment in the pile and go dark wherever it reaches. Such a light doesn't list the pile, which then only fails to shadow that one light.

**Half resolution** (`SHADOWS_PILE_RES=half`) tests one pixel of each 2×2 block in a pass of its own, keeping its depth beside the answer. The shading then takes, of the nine mask texels about each pixel, the one whose depth is nearest its own, so shadows don't bleed across depth edges.

Stencil shadows and pile shadows meet with no special case: a pixel is lit only where its stencil count is zero and no pile blocks the light. Try `SHADOWS_PILE_VIEW=steps` to see the march's cost, brightest where segments graze the piles.

### Balls

Picking up (`cart/trash.rs`) aims along the view, sphere-tracing each pile's field on the CPU. The ball whose surface lies nearest the hit leaves its pile, which is meshed and baked again. The held ball is drawn as an instance of one unit sphere, textured in its own frame so its texture turns with it. It takes light and shadow, but casts none.

Let go, a ball falls straight down (`piles/ball.rs`), moving each frame by at most its **clearance**: the least of its height over the floor and every pile's field at its centre, less its radius. That's the march again, as conservative advancement. The field never overstates, so no frame, however long, carries a ball into a pile. It lands where the clearance runs out, on the same surface the mesh and the shadows show, and joins the pile it met.

## 7. Reading order

Read the module documentation as you go: each says what it's for, and how.

1. `src/main.rs`: the overview and the module map.
2. `src/volumes/mod.rs`, then `still.rs`, with the jobs that run it in `build.rs`, and `extrude/mod.rs` with `extrude.wgsl`: the two kinds of volume.
3. `src/cart/level.rs`: which pairs are still, and the upload.
4. `src/renderer/mod.rs`, then `frame.rs`: what the GPU keeps, and the frame's passes. `targets.rs` and `pipelines.rs` hold the formats and the fixed-function state; `occlusion.rs` the boxes.
5. `src/cart/draw.rs`: the frame from the cart's side.
6. `src/renderer/scene.wgsl` and `src/renderer/deferred.wgsl`: the G-buffer pass, the volumes, and the lighting.
7. `src/piles/mod.rs`, then `pile.rs`, `mesh.rs` and `ball.rs`; `src/renderer/piles.rs`; `src/cart/trash.rs`.
8. `src/lights/`, `src/scenes/`, `src/camera.rs` and `src/tools/` as needed.

## 8. Things to try

- **The debug views** (C), in the mall from "over the railing": volumes, green and red by counting, then counts.
- **`SHADOWS_SCENE=piles`,** then pick balls off a pile (R) and drop them on another; watch the shadows follow.
- **`SHADOWS_PILE_VIEW=classes`** in the piles scene: which pixels were marched, and where the cap is reached.
- **`SHADOWS_PILE_RES=half`** against full, close to a pile's edge.
- **Frame-time logging** (backquote) in each scene: the GPU's time per pass shows where the frame goes, counting first.
- **Change `SLOPE`** in `piles/pile.rs` and `DRAPE_SLOPE` in `deferred.wgsl` together: steeper sheets hug their spheres, shallower ones spread into dunes.
