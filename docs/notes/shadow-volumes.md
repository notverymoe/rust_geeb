# Shadow volumes

**Checked:** 2026-12-14; light boxes, occlusion culling, half-resolution refinement, float depth and trash piles 2026-12-22. Measured on the development machine's NVIDIA GPU only, with the shadows carts ([carts.md](../carts.md)). Per-step times are GPU timestamps; [shadows_hybrid](../../carts/shadows_hybrid/README.md) requires `timestamp-query` and `rg11b10ufloat-renderable`.

The scene for every figure below is the mall (`SHADOWS_SCENE=mall`): 50 point lights, about 690 convex brushes, a normal-mapped carpet on everything, at a fixed 3840×2160, from the hall and the ground floor. Five carts were built to compare; the three in between were removed once these notes held what they showed:

- **Volumes:** CPU-built convex hulls clipped to each light's box, kept between frames ([shadows](../../carts/shadows/README.md)), or extruded to infinity by a compute shader every frame.
- **Shading:** forward, a light pass redrawing the surfaces per light; or deferred, a G-buffer then a fullscreen pass per light, either one light per pass under its own stencil ("single") or four lights per pass through an RGBA8 shadow mask ("masks").
- **The design they point to:** [shadows_hybrid](../../carts/shadows_hybrid/README.md), CPU hulls for still brushes and still lights, GPU extrusion for whatever moves, deferred single.

## Findings

- **Volume fill dominates:** counting volumes into stencil is 50–75% of GPU time in every cart. Which volumes are counted matters more than any shading choice.
- **Clip volumes to the light's box.** Unclipped volumes cost about 1.75× the fill: 9.2 against 5.3 ms counting from the hall with one sample. A bench build that stopped GPU far corners at the box matched the CPU hulls' figure, so the spill past the box is the whole gap. That build was wrong (a caster reaching past the box has corners whose rays never enter it, and its sides collapsed through the box), so clipping on the GPU means cutting faces against the box and capping them: the CPU's half-space construction ported to WGSL, in f32 instead of f64.
- **The GPU build itself is cheap,** 0.16 ms for every brush and light; 0.06 ms for only what moves.
- **The hybrid:** CPU hulls built once for still pairs, GPU extrusion for what moves. Frames 0.9–1.3 ms shorter than all-CPU, as nothing rebuilds on the CPU when the light moves; 0.6 ms more counting, as the moving light's volumes aren't clipped. On web, with no threads, an all-CPU rebuild costs the main thread 1.5–2 ms per moving light in the mall.
- **Deferred pulls ahead of forward as materials cost more.** The stencil forces a pass per light either way; forward's redraws the geometry and samples the material again, deferred's reads the G-buffer. A normal-mapped carpet cost forward 1.4–3.5 ms and deferred 0.1–0.3, and the G-buffer costs 0.5–0.9 ms more than forward's base pass. Over CPU hulls, both blending into the frame, that left them even: deferred single 9.9 / 12.2 GPU ms against forward's 9.7 / 12.5. Deferred with `srgb8` accumulation was 9.4 / 11.5, but forward's light passes weren't tried with it, so that lead isn't like for like.
- **Basic PBR keeps the G-buffer at 12 bytes:** albedo and metalness in `Rgba8UnormSrgb`, an octahedral normal and roughness in `Rgb10a2Unorm`, and depth. Occlusion only touches the ambient and environment terms, which the G-buffer pass writes straight into the frame.
- **Masks lose to single,** by 0.5–1.3 ms. A light's pass costs mostly what any stencil-tested pass over its rectangle costs; writing its mask channel costs half a whole single shading pass. Masks save G-buffer reads and blends, which are the cheap part; they'd pay with a much fatter G-buffer or costly per-pixel setup.
- **Accumulation format:** adding each light into an `srgb8` target of its own, rather than the `Rgba16Float` frame, cut a shading pass by 18–20%. `Rg11b10Ufloat`, also 4 bytes and HDR-capable, saved nothing: the gain is 8-bit unorm blending, not bytes, and 8-bit unorm can't hold HDR. `Rg11b10Ufloat` holds no negatives, so it accumulates in linear BT.2020, each light converted on its way in and the sum converted back; tilers may still gain from it. Its feature showed 100% availability on webgpu.report, Android included, over the twelve weeks to 2026-W50.
- **Shade through the light's box,** not a fullscreen triangle over its screen rectangle. The triangle ran the shader on every unshadowed pixel of the rectangle, outside the box too, only to multiply by zero there. Drawing the box grown past the lighting's slack, its near side with depth `Greater` from outside and its far side with `LessEqual` from inside or near it, cut shading from 2.7–7.7 ms to 0.8–1.3 ms, frames 15–42% shorter, with identical images. Counting is then 55–70% of GPU time.
- **Light occlusion culling** works: each light's box, grown by 2 cm so a ceiling on its boundary isn't a depth tie, drawn against the G-buffer's depth under an occlusion query, and the light skipped while the last result showed it hidden. The queries cost 0.07–0.11 ms. Over box shading it saves only the hidden lights' counting, as hierarchical Z already rejects a hidden box's faces: 1.6 ms over the railing, with 24 of 49 lamps hidden, 0.3 ms from the skylight, nothing in the hall, where every lamp is in view. Results arrive a frame or more late, so a light comes into view that late after a jump.
- **MSAA is expensive because counting runs per sample:** about 3.3× at 4×. Resolving once at the end of the frame costs about 0.5 ms; resolving per pass cost a full-target read and write per light. Deferred has none; render scale supersamples instead.
- **Transparency** can't receive stencil shadows for free in either renderer: the count belongs to the opaque surface behind. For the nearest layer, refill the G-buffer with it after the opaque lighting, count and shade again inside its screen bounds, and composite by its coverage. For particles and deeper layers, test points against the cached CPU hulls for a shadow factor per vertex or per instance. Cutouts are opaque to the renderer and receive shadows, but cast only their geometry's.

## Casters other than brushes

- **Convex meshes** become plane sets at load and take the CPU path; non-convex ones need convex proxies or a decomposition, whose overlapping parts' shadows cost fill twice.
- **Trash piles,** dynamic heaps of spheres with a smooth-union surface, cast through an analytic test in the light shader instead of volumes ([shadows_hybrid](../../carts/shadows_hybrid/README.md), the piles scene). The surface is the smooth minimum of each point's two nearest spheres, which bounds it between the raw spheres and spheres grown by `k/4`, so most segments are decided by a pass over the spheres, and the rest sphere-traced. It works: no self-shadow acne with each test started twice the mesh's error off the surface along a geometric normal, a G-buffer target of its own. It's expensive: with four lights each reaching four piles of 34–60 spheres, 9–20 ms of shading at 4K over none, 2.5–3.6 times less than a naive march. About half is the pass over the spheres, the rest the march, which every lit point on a pile pays to step out of its own pile's blend shell; points within their own pile's bounds take 30–55% of the whole. A hierarchy over each pile's spheres, light lists culled by falloff as well as box, and over-relaxed steps together bought nothing measurable in this scene: the hierarchy's savings in the pass went to a slower march, likely from register pressure, and over-relaxation fails on the grazing steps that cost most. What does pay is baking each pile's field into a 3D texture, refreshed on the GPU only when the pile changes (about 0.36 ms a pile), and marching that instead: 3.5–6 ms, 3.4–4.5 times cheaper, with shadow edges off by 1–6 pixels and no leaks or acne. Testing at half resolution, with a nearest-depth upsample, takes the texture march to 2.9–3.8 ms, mask and shading together. On the spheres, half resolution saves only 1.4–1.9 times, as the mask can't use the stencil or the light's box to skip pixels, and the upsample costs about 0.5 ms. Draped as a sheet over its spheres instead, each sphere's solid the sphere and the cone hanging from it, a pile has no overhangs; its field baked into the 3D texture, now the default, costs no more than the spheres' (2.4–3.3 ms at full resolution, 2.2–2.5 ms at half, 0.35 ms a pile to bake). Casting such a sheet as a heightfield cost more, and was removed: an exact walk over a max-mip of its heights, and relaxed cones, eight sectors a cell, 8–22% faster than the walk but still slower than the texture. A distance field sees how far a shallow segment passes from a pile's flank; a heightfield sees only its height over the sheet below, and the lamps here sit low.
- **Skinned meshes** rebuild every frame. Convex proxies per bone stay on the clipped CPU path, kept slightly inside the mesh so it doesn't land in its own proxy's shadow. Silhouette extrusion of a watertight mesh is the GPU builder's job, unclipped, with Doom 3's faceted self-shadow terminator at low polygon counts.

## Tables

shadows_hybrid keeps only the sheet's baked field, at full or half resolution, and none of the refinement experiment; the other rows were measured in it before they were removed.

**The mall,** GPU time per frame in ms, 2026-12-22:

| | hall | ground floor | walkway | over the railing | in a shop | skylight |
| --- | --- | --- | --- | --- | --- | --- |
| fullscreen shading | 9.64 | 12.20 | 9.72 | 15.28 | 14.21 | 15.22 |
| shading through boxes | 8.21 | 10.21 | 7.64 | 9.78 | 9.56 | 8.80 |
| boxes and occlusion culling | 8.25 | 10.24 | 7.69 | 8.16 | 9.46 | 8.48 |

**The mall, earlier,** hall / ground floor, shading fullscreen, 2026-12-14. The all-CPU rows are the hybrid's renderer over the CPU's volumes for everything, in a cart since removed:

| | frame | GPU | build | count | shade |
| --- | --- | --- | --- | --- | --- |
| hybrid, `Rg11b10Ufloat` | 13.7 / 16.7 ms | 10.4 / 12.9 | 0.06 | 5.6 / 7.7 | 3.2 / 4.1, + 0.16 adding |
| hybrid, frame | 13.8 / 16.6 | 10.4 / 12.8 | 0.06 | 5.7 / 7.8 | 3.2 / 4.1 |
| all-CPU volumes, frame | 15.1 / 17.5 | 10.2 / 12.4 | | 5.1 / 7.2 | 3.6 / 4.3 |
| all-CPU volumes, `srgb8` | 14.5 / 16.7 | 9.5 / 11.6 | | 4.9 / 7.1 | 2.9 / 3.4, + 0.16 adding |

**Trash piles, the spheres' own shape,** shading per frame in ms, four lights reaching four piles, flashlight on, 2026-12-22:

| | overview | across | close | floor |
| --- | --- | --- | --- | --- |
| no pile test | 1.05 | 1.14 | 1.05 | 1.10 |
| naive march over every sphere | 30.7 | 24.1 | 75.2 | 38.8 |
| bounded, a flat pass and plain steps | 12.2 | 10.1 | 20.7 | 12.6 |
| bounded, no march | 4.9 | 5.8 | 10.6 | 7.2 |
| bounded, hierarchy and over-relaxed steps | 13.1 | 9.5 | 20.8 | 11.9 |
| the same, no march | 4.3 | 4.2 | 9.2 | 5.3 |
| spheres, half resolution (shading + mask) | 1.55 + 6.74 | 1.73 + 5.10 | 1.55 + 9.26 | 1.66 + 6.05 |
| baked texture | 3.83 | 3.54 | 6.05 | 4.36 |
| baked texture, half resolution | 1.55 + 1.60 | 1.75 + 1.37 | 1.57 + 2.26 | 1.68 + 1.82 |

**Trash piles, the sheet,** shading per frame in ms, three lights, flashlight off, 2026-12-22. The heightfield rows sampled a similar sheet on a 128-a-side grid:

| | overview | across | close | floor |
| --- | --- | --- | --- | --- |
| no pile test | 0.74 | 0.76 | 0.50 | 0.67 |
| baked texture, spheres' shape | 3.11 | 2.60 | 2.66 | 3.33 |
| baked texture, sheet, 48-step cap | 3.04 | 2.65 | 2.41 | 3.27 |
| the same, half resolution (shading + mask) | 1.17 + 1.36 | 1.19 + 1.11 | 0.81 + 1.42 | 1.07 + 1.47 |
| baked texture, sheet, 128-step cap, as shipped | 3.61 | 2.86 | 2.62 | 3.58 |
| heightfield max-mip walk | 3.66 | 3.09 | 3.01 | 4.52 |
| relaxed cones | 3.40 | 2.85 | 2.36 | 3.68 |

The 48-step cap left lit cracks across baked shadows, where segments skim a crease between two lobes, and they swept along walls as lights moved; 128 clears them for 10–20% more shading. Each texture read loses an eighth of a voxel, which halves the pixels where the texture's shadow is lit and the exact test's isn't; a quarter overshoots.

## Dead ends

- **Finite extrusion,** stopping far corners at the box's extent along each face's normal: no gain. It bounds depth, not the spill to the sides.
- **4-bit stencil counters,** two lights to an 8-bit stencil: a pixel inside 16 of one light's volumes, behind a staircase or a colonnade, reads as lit, and only the cheap stencil clears are saved.
- **Half-resolution counting with full-resolution refinement:** count once per 2×2 block, flag the blocks whose four pixels could count differently, and count again at full resolution only there, under a stencil test reading a refine bit. On NVIDIA that test isn't rejected early in bulk: counting under it on a stencil with no bit set still cost 57–60% of plain counting (2.4 / 4.0 ms against 4.3 / 6.6, hall / ground floor). With the half-resolution count and the seeding pass (1.3–1.8 ms), that passes plain counting before any flags. The flags themselves were 8–15% of the texels volumes cover, holding 14–21% of the fill, mostly from edges: those between faces turned the same way flag more than silhouettes. Front caps flagged little; box-clip faces lying on ceilings and back walls flagged most of the depth case, unless each pixel's depth was tested on its own. A flag can't come from the counting draw, as a fragment failing the depth test writes no colour, so flagging is a second, fully shaded draw of every volume. Untested on AMD, whose hierarchical stencil works differently.
- **`Depth32FloatStencil8`:** counting into it was 7–45% slower, frames 6–28%, as NVIDIA stores it in 64 bits a pixel; images differed by under 8 pixels at 960×540. AMD's Vulkan driver has no 24-bit depth-stencil, so it gets float depth either way. Fixed point stays within the lighting's 1 cm slack out to about 130 m.
- **Rasterising volumes in compute:** volume triangles are large, where fixed-function stencil, compressed and hierarchical, wins. Compute can reach the stencil only by copying a buffer into its aspect.

## Robustness

- **Box slack:** a surface lying on a light box's boundary, as a ceiling over a shop lamp does, interpolates or reconstructs its position a hair either side of it, and the light drops out in specks. Every light reaches a centimetre past its box.
- **Centroid interpolation** of the world position under MSAA: a partly covered pixel's centre can lie outside the triangle, the scene and the light's box.
- **An enclosure:** volumes over the void had no surface to fail against and cost fill for nothing; a non-casting box around the scene fixed it.

## Future work

- **Caster culling and clamping** (CC Shadow Volumes, Lloyd et al., 2004): drop casters whose shadows land on nothing visible, and clamp volumes to the receivers' depth range. More work than occlusion culling.
- **Still-volume builds run as jobs** in `shadows_hybrid` (2026-12-28), one for each still brush, ending in a single upload. The mall's 4060 volumes are 62 ms of work on one thread. Natively they're done in 9 ms. In the browsers they take 53 ms of work in Chrome and 84 in Firefox, done after 527 and 583 ms on a real display, over 13 and 23 ticks, with an upload of 2 and 5 ms. Headless it's about 200 ms, so most of the wait is the cart's first frames being slow, not the jobs. `shadows` still builds its own on the main thread, before its first frame, as it's the simpler one to learn from.
- **Other GPUs:** AMD, which has no 24-bit depth-stencil so reversed Z helps, and whose hierarchical stencil could reject the refinement test where NVIDIA's doesn't (the experiment is in shadows_hybrid's history, before its restructure); and tile-based mobile GPUs, where the masks, accumulation and MSAA results could reorder.
