# Retro rendering and texture density

**Checked:** 2026-12-01, from discussion; the WGSL hasn't been run. **For:** later rendering utilities (`geeb_draw`) and the PS1 corridor cart (`../milestones/carts.md`). There's no detail file; this is the whole note.

## Texture density at 640×360

- **Pixels per metre** on a surface facing the camera at distance `d`: `H / (2 × d × tan(fov_y / 2))`. With `H = 360` and a 60° vertical FOV (about 91° horizontal at 16:9), that's about `312 / d`: 624 at 0.5 m, 312 at 1 m, 156 at 2 m, 78 at 4 m, 39 at 8 m. The numbers scale with the target's height, so a 720-line scene layer (`../milestones/later-decisions.md`, D22) doubles them.
- **Author for the distance the player usually sees a surface from.** Detail beyond 1:1 there never reaches the screen: mipmaps discard it, and it still costs memory, download size and, on web, main-thread decode time.
- **Smooth look** (linear filtering, mipmaps, anisotropy, MSAA):
  - World surfaces: about 128 texels per metre, 1:1 at about 2.4 m, so a 256² texture covers 2 m.
  - Props seen up close: up to 256 texels per metre.
  - Characters: one filling the screen's height spans 360 pixels, so about 512² for a hero character's atlas and 256² for the rest.
- **Chunky look** (nearest sampling, mostly magnified): 32 to 64 texels per metre. Doom and Quake are about 32 (one texel per map unit, with the player about 56 units tall). Surfaces closer than 5 to 10 m are magnified, which nearest sampling keeps stable; distant ones still need mipmaps or they shimmer.
- **Anisotropic filtering** keeps floors and walls at grazing angles sharp, where mipmaps alone blur them. In WebGPU, `maxAnisotropy` above 1 requires linear mag, min and mipmap filters, so it can't be combined with nearest sampling.
- **MSAA** smooths geometry edges only, not texture aliasing. Alpha-tested cutouts (foliage, fences) need alpha-to-coverage.

## PS1 affine texture mapping

- The PS1 interpolated UVs linearly in screen space, with no perspective correction, so textures swim and bend on polygons that span a large depth range.
- In WGSL it's one attribute: `@interpolate(linear)` interpolates in screen space without perspective correction.

```wgsl
struct VertexOut {
    @builtin(position) position: vec4f,
    // Screen-space interpolation with no perspective correction, as on the PS1.
    @location(0) @interpolate(linear) uv: vec2f,
}
```

- **Strength is a mesh property:** the warp grows with a polygon's on-screen size and depth range, which is why PS1 games subdivided large polygons near the camera. Tessellation is the authoring control.
- **A strength slider:** also pass `uv / w` and `1 / w` (clip-space `w`), both `linear`. Their ratio is the perspective-correct UV, and mixing it with the affine UV fades the effect in and out.

## PS1 vertex snapping

- The PS1 rasterised from integer screen coordinates, with no subpixel precision, so vertices jump between pixels as the camera moves and geometry wobbles.
- In the vertex shader, snap the projected position to a pixel grid and multiply back by `w`:

```wgsl
// Snaps a clip-space position to a pixel grid, as the PS1 had no subpixel precision.
fn snap_to_grid(clip: vec4f, grid: vec2f) -> vec4f {
    // Vertices at or behind the camera plane can't be projected, so they stay unsnapped.
    if clip.w <= 1e-4 {
        return clip;
    }
    let ndc = clip.xy / clip.w;
    let pixel = round((ndc * 0.5 + 0.5) * grid);
    let snapped = (pixel / grid - 0.5) * 2.0;
    return vec4f(snapped * clip.w, clip.zw);
}
```

- **The grid** is the target's size for the authentic look, or a coarser grid (320×180, say) to exaggerate it.
- **Shared vertices snap identically,** so watertight meshes don't crack; T-junctions can open.
- **Transform jitter:** the PS1's fixed-point geometry transforms added their own wobble. Quantising view-space positions imitates that too, if wanted.

## Unreal's texture-space dither

- Unreal's software renderer (1998) offset texture coordinates by an ordered per-pixel pattern before a nearest-texel fetch. The eye averages the picks over each 2×2 block, which approximates bilinear filtering for one fetch instead of four. At high resolution it reads as filtering; at 240 to 360 lines the pattern shows as a deliberate, stable grain.
- **The offsets** cover each axis evenly over the 2×2 cell. These values are illustrative; Unreal's own pattern is in Tim Sweeney's flipcode post, "Texturing As In Unreal".

```wgsl
// A 2×2 ordered pattern of sub-texel offsets, indexed by framebuffer pixel.
const DITHER_OFFSETS = array<vec2f, 4>(
    vec2f(0.125, 0.625),
    vec2f(0.625, 0.125),
    vec2f(0.875, 0.375),
    vec2f(0.375, 0.875),
);

fn sample_dithered(tex: texture_2d<f32>, nearest: sampler, uv: vec2f, pixel: vec2f) -> vec4f {
    let cell = vec2u(pixel) & vec2u(1u);
    let offset = DITHER_OFFSETS[cell.y * 2u + cell.x];
    let size = vec2f(textureDimensions(tex));
    // Centring the offsets on zero makes the average pick match bilinear's weights.
    let dithered = uv + (offset - 0.5) / size;
    // Derivatives come from the undithered UV, since the dither would skew mip selection.
    return textureSampleGrad(tex, nearest, dithered, dpdx(uv), dpdy(uv));
}
```

- **Mip levels:** the offsets are in base-level texels, so the dither fades on lower mips. Computing the LOD and using that level's size keeps it constant.
- **Scaling:** it's anchored to framebuffer pixels, so it stays crisp under integer scaling. In a scene layer upscaled with bilinear filtering (D22), it blurs into something close to real bilinear.
- **Filtering:** it needs nearest sampling, so no anisotropic filtering.
