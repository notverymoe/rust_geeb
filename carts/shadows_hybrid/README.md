# shadows_hybrid

Stencil shadow volumes for convex brushes, built where each kind is cheapest, with deferred shading: the design the shadow-volume experiments point to ([notes](../../docs/notes/shadow-volumes.md)). Run it with `cargo run -p shadows_hybrid`, or `scripts/web/serve.sh shadows_hybrid`. The scene, `SHADOWS_SCENE`, controls, debug views, capture and benchmarking (`SHADOWS_BENCH`) are the original's ([shadows](../shadows/README.md)).

## Volumes

- **Still:** a still brush's volume for a still light is a convex hull clipped to the light's box, built on the CPU once at load and kept, as in [shadows](../shadows/README.md). Clipping keeps its fill down, and it never changes. Each frame the CPU picks z-pass or z-fail for it against the near-plane pyramid, and it's drawn from its own slot.
- **Moving:** every mover's volume for every light, and every brush's for the moving light, extruded by a compute shader every frame (below, "Extrusion"). Moving costs the CPU only a write of the mover or the light. These volumes aren't clipped to the light's box: their back caps stop just past it, but their sides spill out around it, so they cost more fill, though only for what moves. The compute shader picks z-pass or z-fail itself.

## Extrusion

One workgroup builds one brush's volume for one light (`volumes.wgsl`), in four steps with a barrier between each, so every part reads the same lit flags and the volume is closed by how it's indexed:

1. **Lit faces:** a face is lit if the light is in front of its plane by more than `LIT_MARGIN`, a few f32 steps, so a light lying in a face's plane leaves it unlit however the dot product rounds.
2. **Far corners and claims:** each unlit face's corners are pushed away from the light, each along its vertex's direction, onto the plane parallel to the face at the light box's extent along its normal, which has the whole box on the light's side; a face already past the box keeps its corners. A corner whose direction barely approaches that plane, so it would land more than 256 times its distance from the light away, goes to infinity (`w` = 0) instead. That's decided per corner, so a back cap can mix the two; it stays closed, as every triangle reads the same far vertex for a corner. Every part then claims its indices: a lit face is a front cap, fanned from its centre as surfaces are; an unlit face's far corners are its back cap; a silhouette edge, between a lit and an unlit face, is a side; an edge between two unlit faces is a stitch between their back caps, which have separate far corners, plus two degenerate spokes along its ends' rays.
3. **Reserve:** the volume goes to z-fail if its brush's bounds, grown by the most the side tilt can widen it, aren't wholly outside one plane of the region where a volume could break z-pass (`z_fail_region` in `shadow.rs`): the hull of the light, the eye and the near rectangle, plus a plane behind the light. One invocation reserves the workgroup's indices in the light's draw with an atomic add.
4. **Indices,** wound counter-clockwise from outside.

Each silhouette vertex's direction is turned out by the miter of its two silhouette edges' side normals, `SIDE_TILT` per unit distance, at most `MITER_LIMIT` times that, so neighbouring volumes overlap instead of meeting on a shared plane, as the CPU's turned side planes do.

The dispatch covers every brush for every light; a workgroup returns at once, before any barrier, if its brush lies outside the light's box or if both stand still. Each light's index buffer regions hold only what it can build: every brush's most for the moving light, the movers' alone for a still one. A light's still and moving volumes count into the same stencil, in one pass: still caps and sides from their slots, then the four indirect draws the compute pass filled.

## Shading

1. **G-buffer pass:** every surface once, with the carpet's colour and normal maps sampled here and only here. Depth, albedo (`Rgba8UnormSrgb`), the bent normal (`Rgb10a2Unorm`), and the ambient term straight into the frame.
2. **Per light, inside the screen rectangle its box covers:** count its volumes into a fresh stencil, in a pass with no colour target; then a fullscreen triangle reads the G-buffer and adds the light where the count is zero. Depth and stencil are attached read-only, so depth can be sampled in the same pass, and the stencil test rejects shadowed pixels before the shader runs. Each pixel's world position is rebuilt from its depth through the inverse of the camera's transform.

A fullscreen pass lights each pixel once, so the forward cart's guard against two coplanar faces both adding the light isn't needed. Masks, four lights shaded per pass through an RGBA8 shadow mask, are left out: they lost to one light per pass at every size measured.

There's no MSAA: a multisampled G-buffer multiplies its memory and bandwidth by the sample count, and lighting it properly means shading per sample. A render scale above 1 (Tab) supersamples instead.

Where the device can render `Rg11b10Ufloat` (the optional `RG11B10UFLOAT_RENDERABLE` feature), the lights add up in a target of that format, in linear BT.2020, and one pass adds it into the frame, back in BT.709. The format is unsigned and the frame holds wide gamut as negative BT.709 components, which BT.2020 doesn't need. Each light is shaded in BT.709 and converted on its way out, so shading doesn't depend on where the lights add up. GEEB requests no optional features, so in practice the lights add into the frame.

## Reading order

Read the [shadows](../shadows/README.md) cart and its [guide](../shadows/guide.md) first: the still volumes, the counting and every robustness rule are theirs. Then:

1. `src/main.rs`: which pairs are still and which move, the level build, then the frame step by step.
2. `src/volumes.wgsl`: the extrusion, a workgroup per brush and light. `src/volumes.rs`: its buffers and dispatch, and `src/volumes/tests.rs`, which read the built volumes back and check them.
3. `src/shadow.rs`: the still volumes, and the z-fail region both builders use.
4. `src/renderer.rs`: the passes, and both kinds of volume counting into one stencil.
5. `src/scene.wgsl` and `src/deferred.wgsl`: the G-buffer, and shading from it.

## Measured

GPU timestamps per step, in a bench build that asks for the timestamp features and `RG11B10UFLOAT_RENDERABLE`; the textured mall at a fixed 3840×2160, hall / ground floor, 2026-12-14:

| | frame | GPU | build | count | shade |
| --- | --- | --- | --- | --- | --- |
| hybrid, `Rg11b10Ufloat` | 13.7 / 16.7 ms | 10.4 / 12.9 | 0.06 | 5.6 / 7.7 | 3.2 / 4.1, + 0.16 adding |
| hybrid, frame | 13.8 / 16.6 | 10.4 / 12.8 | 0.06 | 5.7 / 7.8 | 3.2 / 4.1 |
| all-CPU volumes, frame | 15.1 / 17.5 | 10.2 / 12.4 | | 5.1 / 7.2 | 3.6 / 4.3 |
| all-CPU volumes, `srgb8` | 14.5 / 16.7 | 9.5 / 11.6 | | 4.9 / 7.1 | 2.9 / 3.4, + 0.16 adding |

- **Frames are 0.9–1.3 ms shorter than the all-CPU cart's,** both adding into the frame: the CPU no longer rebuilds every brush's volume for the moving light each tick.
- **Counting costs 0.6 ms more:** the moving light's volumes spill past its box. That's the trade for a CPU that does nothing when things move.
- **`Rg11b10Ufloat` accumulation saved nothing here,** on NVIDIA: shading took the same time as blending into the `Rgba16Float` frame, so the extra pass makes it a little slower overall. Its images agree with the frame's to within 0.5% almost everywhere, so the path is correct; whether it pays depends on the GPU. `srgb8` did save 18–20%, so the saving comes from blending 8-bit unorm, not from halving the bytes.

The all-CPU rows are this renderer over the CPU's volumes for everything, measured in a cart since removed, in a later run than the notes' figures for the same setup, which they differ from by up to 0.3 ms. The hybrid's images were checked against that cart and an all-GPU one, also removed, on every viewpoint of both scenes, at rest and with everything moved on 3 seconds: they match the all-CPU cart's where the hybrid's volumes are CPU-built, and the all-GPU cart's where they're GPU-built, to within 60 pixels, all along shadow edges.
