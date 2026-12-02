# Retro rendering and texture density

**Checked:** 2026-12-01, from discussion; the WGSL hasn't been run.

## Texture density at 640×360

- **Pixels per metre** at distance `d`: `H / (2d × tan(fov_y / 2))`. At H = 360 and a 60° vertical FOV, about `312 / d`: 312 at 1 m, 78 at 4 m.
- **Author for the usual viewing distance.** Detail beyond 1:1 never reaches the screen, and still costs memory, download and web decode time.
- **Smooth look:** world surfaces at about 128 texels per metre (a 256² texture covers 2 m), close props up to 256, a hero character's atlas at 512².
- **Chunky look:** 32–64 texels per metre, nearest-sampled. Doom and Quake are about 32. Distant surfaces still need mipmaps, or they shimmer.
- **Anisotropy** keeps grazing floors sharp. In WebGPU it needs linear mag, min and mip filters, so it can't be combined with nearest.

## MSAA

- **WebGPU allows only 1 and 4 samples,** so 4 is the portable count. `Rgba16Float` supports MSAA in core WebGPU.
- **At 640×360:** 7.4 MB for 4× `Rgba16Float`, 3.7 MB for 4× `Depth32Float`. On tilers, resolve in the pass and store the multisampled attachments with `Discard`.
- **It smooths geometry edges only.** Texture aliasing needs mipmaps and anisotropy; cutouts need alpha-to-coverage.
- **A depth target must match** its colour attachment's sample count.

## PS1 affine mapping

- `@interpolate(linear)` on the UV gives screen-space interpolation with no perspective correction.
- The warp grows with a polygon's screen size and depth range, so tessellation controls the strength.
- **A strength slider:** also pass `uv / w` and `1 / w` (both `linear`), and mix their ratio with the affine UV.

## PS1 vertex snapping

The PS1 had no subpixel precision, so vertices jump between pixels as the camera moves. In the vertex shader:

1. Divide the clip-space position by `w` to get normalised device coordinates.
2. Map them to the pixel grid (`(ndc × 0.5 + 0.5) × grid`), round, and map back.
3. Multiply by `w` again, keeping `z` and `w` as they were.

- **Skip vertices at or behind the camera plane** (`w` near zero or below): they can't be projected, so they stay unsnapped.
- **The grid** is the target's size, or coarser to exaggerate it.
- **Shared vertices snap identically,** so watertight meshes don't crack; T-junctions can.

## Texture-space dither (Unreal, 1998)

Offset each UV by an ordered 2×2 pattern before one nearest fetch. The eye averages the four picks into something close to bilinear filtering, for one fetch instead of four. At 360 lines it shows as a stable grain.

1. Pick the pattern cell from the framebuffer pixel: its x and y, each modulo 2.
2. Look up that cell's sub-texel offset. The four offsets cover each axis evenly over the cell; one illustrative set is (0.125, 0.625), (0.625, 0.125), (0.875, 0.375) and (0.375, 0.875). Unreal's own pattern is in Tim Sweeney's flipcode post, "Texturing As In Unreal".
3. Centre the offset on zero (subtract 0.5), so the average pick matches bilinear's weights, and divide by the texture's size to get it in UV units.
4. Sample with a nearest sampler at the offset UV, passing the derivatives of the undithered UV explicitly, since the dither would skew mip selection.

- **Mips:** the offsets are in base-level texels, so the dither fades on lower mips. Use the sampled level's size to keep it constant.
- **It needs nearest sampling,** so no anisotropy.
