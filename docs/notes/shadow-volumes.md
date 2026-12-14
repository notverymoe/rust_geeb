# Shadow volumes

**Checked:** 2026-12-14, measured on the development machine's NVIDIA GPU only, with the shadows carts ([carts.md](../carts.md)). Per-step times are GPU timestamps from a bench build that requests the timestamp features GEEB doesn't.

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
- **MSAA is expensive because counting runs per sample:** about 3.3× at 4×. Resolving once at the end of the frame costs about 0.5 ms; resolving per pass cost a full-target read and write per light. Deferred has none; render scale supersamples instead.
- **Transparency** can't receive stencil shadows for free in either renderer: the count belongs to the opaque surface behind. For the nearest layer, refill the G-buffer with it after the opaque lighting, count and shade again inside its screen bounds, and composite by its coverage. For particles and deeper layers, test points against the cached CPU hulls for a shadow factor per vertex or per instance. Cutouts are opaque to the renderer and receive shadows, but cast only their geometry's.

## Casters other than brushes

- **Convex meshes** become plane sets at load and take the CPU path; non-convex ones need convex proxies or a decomposition, whose overlapping parts' shadows cost fill twice.
- **Skinned meshes** rebuild every frame. Convex proxies per bone stay on the clipped CPU path, kept slightly inside the mesh so it doesn't land in its own proxy's shadow. Silhouette extrusion of a watertight mesh is the GPU builder's job, unclipped, with Doom 3's faceted self-shadow terminator at low polygon counts.

## Dead ends

- **Finite extrusion,** stopping far corners at the box's extent along each face's normal: no gain. It bounds depth, not the spill to the sides.
- **4-bit stencil counters,** two lights to an 8-bit stencil: a pixel inside 16 of one light's volumes, behind a staircase or a colonnade, reads as lit, and only the cheap stencil clears are saved.
- **Rasterising volumes in compute:** volume triangles are large, where fixed-function stencil, compressed and hierarchical, wins. Compute can reach the stencil only by copying a buffer into its aspect.

## Robustness

- **Box slack:** a surface lying on a light box's boundary, as a ceiling over a shop lamp does, interpolates or reconstructs its position a hair either side of it, and the light drops out in specks. Every light reaches a centimetre past its box.
- **Centroid interpolation** of the world position under MSAA: a partly covered pixel's centre can lie outside the triangle, the scene and the light's box.
- **An enclosure:** volumes over the void had no surface to fail against and cost fill for nothing; a non-casting box around the scene fixed it.

## Future work

- **Light occlusion culling:** in the mall many lamps sit behind walls on other floors. Draw each light's box against depth under an occlusion query, core WebGPU, and use last frame's result to skip a hidden light's count and shade. It goes after the dominant cost, and is untested.
- **Caster culling and clamping** (CC Shadow Volumes, Lloyd et al., 2004): drop casters whose shadows land on nothing visible, and clamp volumes to the receivers' depth range. More work than occlusion culling.
- **Still-volume builds as a B3 workload:** building every still hull at load is single-threaded and unmeasured in the mall. It's many independent, CPU-heavy, cancellable jobs that end in buffer writes on the main thread, so a real workload for the job system and the load thrasher alongside its file loads, and the threaded CPU builder a game would want.
- **Other GPUs:** AMD, which has no 24-bit depth-stencil so reversed Z helps, and tile-based mobile GPUs, where the masks, accumulation and MSAA results could reorder.
