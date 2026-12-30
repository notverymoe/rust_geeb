// Scene shaders: the G-buffer pass, the shadow volumes, and the debug views.
// The lighting reads the G-buffer in `deferred.wgsl`.
//
// Each `@vertex` or `@fragment` function is an entry point a pipeline
// names (`renderer/pipelines.rs`): `vs_` for vertex shaders, `fs_` for
// fragment shaders. `renderer/mod.rs` introduces shaders, bind groups and
// pipelines.
//
// Positions are `@invariant`. The G-buffer pass and the edge overlay are
// separate pipelines, compiled separately, and the overlay tests depth
// `Equal` against what the G-buffer pass wrote. Without `@invariant` a
// compiler may evaluate the same transform slightly differently in each,
// and `Equal` would fail on scattered pixels.

// `inverse_view_proj` takes clip space back to the world; the lighting
// reads it to place each sample from its depth.
struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
};

// Set from `CHECKERBOARD` in renderer/pipelines.rs when each pipeline is created.
override CHECKERBOARD: bool = false;

@group(0) @binding(0) var<uniform> camera: Camera;

// What surfaces wear (renderer/material.rs), a layer for each material, read by
// the G-buffer pass only.
@group(1) @binding(0) var material_colour: texture_2d_array<f32>;
@group(1) @binding(1) var material_normal: texture_2d_array<f32>;
@group(1) @binding(2) var material_sampler: sampler;

struct SurfaceOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // x: 0 along the polygon side opposite the fan's centre, 1 at the
    // centre. y: 0 and 1 at that side's two corners.
    @location(2) edge: vec2<f32>,
    // Which layer of the material it wears.
    @location(3) @interpolate(flat) layer: u32,
};

@vertex
fn vs_surface(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) edge: vec2<f32>,
    @location(5) layer: f32,
) -> SurfaceOut {
    var out: SurfaceOut;
    out.clip = camera.view_proj * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.edge = edge;
    out.layer = u32(layer);
    return out;
}

// Squares per texture repeat, along each axis.
const CHECKER_SQUARES: f32 = 8.0;

// A box-filtered checkerboard: 0 or 1 up close, fading to 0.5 where a
// pixel covers several squares, instead of aliasing into moire. The
// filter width comes from screen-space derivatives, which is how a mipmap
// would pick its level. Derivatives need uniform control flow, so this is
// always evaluated and the result selected afterwards.
fn checker(uv: vec2<f32>) -> f32 {
    let p = uv * CHECKER_SQUARES;
    let w = fwidth(p) + 1e-4;
    // Integral of a square wave over the pixel footprint, per axis.
    let i = 2.0 * (abs(fract((p - 0.5 * w) * 0.5) - 0.5) - abs(fract((p + 0.5 * w) * 0.5) - 0.5)) / w;
    return 0.5 - 0.5 * i.x * i.y;
}

// The world directions in which u and v grow across a face with normal
// `n`, as the columns of a tangent frame with `n` last. UVs are a paraxial
// projection (`planar_uv` in geometry/texture.rs): the face's dominant axis is
// dropped and the other two kept. So `dP/du` is the axis kept for u, slid
// along the dropped axis back onto the face's plane, and likewise for v.
// On a face square to an axis that's the axis itself; on a slanted one it
// follows the stretch the projection gives the texture.
fn paraxial_frame(n: vec3<f32>) -> mat3x3<f32> {
    let a = abs(n);
    var u_axis = vec3<f32>(1.0, 0.0, 0.0);
    var v_axis = vec3<f32>(0.0, 1.0, 0.0);
    var dropped = vec3<f32>(0.0, 0.0, 1.0);
    if a.x >= a.y && a.x >= a.z {
        u_axis = vec3<f32>(0.0, 1.0, 0.0);
        v_axis = vec3<f32>(0.0, 0.0, 1.0);
        dropped = vec3<f32>(1.0, 0.0, 0.0);
    } else if a.y >= a.z {
        v_axis = vec3<f32>(0.0, 0.0, 1.0);
        dropped = vec3<f32>(0.0, 1.0, 0.0);
    }
    let along = dot(n, dropped);
    let t = normalize(u_axis - dropped * (dot(n, u_axis) / along));
    let b = normalize(v_axis - dropped * (dot(n, v_axis) / along));
    return mat3x3<f32>(t, b, n);
}

// The normal map's bend at a point, in the surface's frame. The map holds x
// and y, and z follows from them, since a normal is a unit long and never
// points into the surface.
fn normal_map(uv: vec2<f32>, layer: u32) -> vec3<f32> {
    let xy = textureSample(material_normal, material_sampler, uv, layer).xy * 2.0 - 1.0;
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// The G-buffer pass's targets. The frame gets the ambient floor, so the
// lights add onto it.
struct GBuffer {
    @location(0) frame: vec4<f32>,
    // In an sRGB target: 8 bits are plenty for a colour no brighter than 1.
    @location(1) albedo: vec4<f32>,
    // Mapped from -1..1 to 0..1, in a 10-bit target.
    @location(2) normal: vec4<f32>,
    // The interpolated vertex normal, before the normal map bends it, as
    // `normal` is stored.
    @location(3) geometry: vec4<f32>,
};

// G-buffer pass: lays depth, writes the surface for the lighting to read,
// albedo from the colour map and the face's normal bent by the normal map,
// and writes the ambient floor.
@fragment
fn fs_gbuffer(in: SurfaceOut) -> GBuffer {
    let squares = mix(0.85, 1.0, checker(in.uv));
    let colour = textureSample(material_colour, material_sampler, in.uv, in.layer).rgb * select(1.0, squares, CHECKERBOARD);
    let bump = normal_map(in.uv, in.layer);
    let normal = normalize(paraxial_frame(normalize(in.normal)) * bump);
    let ambient = vec3<f32>(0.007, 0.007, 0.0105);
    var out: GBuffer;
    out.frame = vec4<f32>(colour * ambient, 1.0);
    out.albedo = vec4<f32>(colour, 1.0);
    out.normal = vec4<f32>(normal * 0.5 + 0.5, 0.0);
    out.geometry = vec4<f32>(normalize(in.normal) * 0.5 + 0.5, 0.0);
    return out;
}

// Trash piles and balls, which have no authored UVs: the material is
// projected along all three axes and the three blended by how squarely the
// surface faces each, `|n|` to the `TRIPLANAR_SHARPNESS`, so each seam
// between projections is a short crossfade rather than a cut.
struct TriplanarOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    // Where the surface lies in the texture's frame, in metres: the world for
    // a pile, the ball's own frame for a ball, so its texture moves with it.
    @location(1) texture_position: vec3<f32>,
    // Which layer of the material it wears.
    @location(2) @interpolate(flat) layer: u32,
};

// `geometry/texture.rs`'s, so piles and balls show the material at the brushes' scale.
const WORLD_UNITS_PER_REPEAT: f32 = 2.0;
// How sharply the projections hand over: higher narrows the crossfade.
const TRIPLANAR_SHARPNESS: f32 = 4.0;

// A pile's surface, in world positions.
@vertex
fn vs_pile(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(5) layer: f32,
) -> TriplanarOut {
    var out: TriplanarOut;
    out.clip = camera.view_proj * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.texture_position = position;
    out.layer = u32(layer);
    return out;
}

// A ball: the unit sphere, scaled by the instance's radius in `ball.w` and
// moved to its centre in `ball.xyz`.
@vertex
fn vs_ball(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(4) ball: vec4<f32>,
    @location(5) layer: f32,
) -> TriplanarOut {
    let local = position * ball.w;
    var out: TriplanarOut;
    out.clip = camera.view_proj * vec4<f32>(ball.xyz + local, 1.0);
    out.normal = normal;
    out.texture_position = local;
    out.layer = u32(layer);
    return out;
}

// One projection of the material's `layer` at `uv`, with `u_axis` and `v_axis` the
// directions u and v grow in: its colour, and the normal map's tilt as a
// vector across the projection's plane, to add to the surface's normal.
struct Projection {
    colour: vec3<f32>,
    tilt: vec3<f32>,
};

fn projection(uv: vec2<f32>, layer: u32, u_axis: vec3<f32>, v_axis: vec3<f32>) -> Projection {
    let squares = mix(0.85, 1.0, checker(uv));
    let colour = textureSample(material_colour, material_sampler, uv, layer).rgb * select(1.0, squares, CHECKERBOARD);
    let bump = normal_map(uv, layer);
    return Projection(colour, u_axis * bump.x + v_axis * bump.y);
}

// G-buffer pass for piles and balls, as `fs_gbuffer`. Each projection keeps
// the axes the brushes' paraxial UVs keep. The normal is the surface's,
// tilted by the blend of the projections' tilts (a UDN blend): it keeps the
// surface's own shading, and a seam can't turn the bumps inside out.
@fragment
fn fs_gbuffer_triplanar(in: TriplanarOut) -> GBuffer {
    let n = normalize(in.normal);
    var weights = pow(abs(n), vec3<f32>(TRIPLANAR_SHARPNESS));
    weights /= weights.x + weights.y + weights.z;
    let p = in.texture_position / WORLD_UNITS_PER_REPEAT;
    let x = projection(p.yz, in.layer, vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0));
    let y = projection(p.xz, in.layer, vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0));
    let z = projection(p.xy, in.layer, vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0));
    let colour = x.colour * weights.x + y.colour * weights.y + z.colour * weights.z;
    let normal = normalize(n + x.tilt * weights.x + y.tilt * weights.y + z.tilt * weights.z);
    let ambient = vec3<f32>(0.007, 0.007, 0.0105);
    var out: GBuffer;
    out.frame = vec4<f32>(colour * ambient, 1.0);
    out.albedo = vec4<f32>(colour, 1.0);
    out.normal = vec4<f32>(normal * 0.5 + 0.5, 0.0);
    out.geometry = vec4<f32>(n * 0.5 + 0.5, 0.0);
    return out;
}

// Debug edge overlay: the surfaces drawn again, depth `Equal` against the
// G-buffer pass, darkening a line about a pixel wide inside each polygon
// side, broken for a pixel or so at every corner, inserted ones included.
// Dividing `edge` by its change across a pixel turns it into distances in
// pixels, so the line keeps its width at any distance or angle. Drawn with
// the surface itself, it can't lose a depth test to it, as lines drawn over
// the surface could.
@fragment
fn fs_edges(in: SurfaceOut) -> @location(0) vec4<f32> {
    let to_side = in.edge.x / max(fwidth(in.edge.x), 1e-6);
    let to_corner = min(in.edge.y, 1.0 - in.edge.y) / max(fwidth(in.edge.y), 1e-6);
    // Full strength out to a pixel from the side, fading over the next
    // half pixel, so the pixels along the side are fully covered.
    let line = clamp(1.5 - to_side, 0.0, 1.0);
    let past_corner = clamp(to_corner - 1.0, 0.0, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, 0.5 * line * past_corner);
}

// Shadow volumes only touch stencil; positions use the same transform. The
// volume pipelines have no fragment stage: their passes have no colour
// target.
@vertex
fn vs_volume(@location(0) position: vec3<f32>) -> @invariant @builtin(position) vec4<f32> {
    return camera.view_proj * vec4<f32>(position, 1.0);
}

// The moving volumes, extruded on the GPU, are homogeneous: a far vertex may
// have `w` = 0, a point at infinity, which the infinite reversed-Z
// projection puts at depth 0. Caps and sides are drawn by different
// pipelines and share their far corners, so `@invariant` keeps those
// corners bit-identical, as it keeps the surfaces'.
@vertex
fn vs_moving_volume(@location(0) position: vec4<f32>) -> @invariant @builtin(position) vec4<f32> {
    return camera.view_proj * position;
}

// Debug view of the volumes: which counting each one uses. Set per
// pipeline, from `Counting`.
override DEBUG_Z_FAIL: bool = false;

// Every fragment of every volume face, added over the frame with no depth
// test: brightness is how many volume faces cover the pixel, which is what
// counting them costs in fill. Green for z-pass, red for z-fail.
@fragment
fn fs_debug_volume() -> @location(0) vec4<f32> {
    return select(vec4<f32>(0.0, 0.05, 0.015, 0.0), vec4<f32>(0.07, 0.0, 0.0, 0.0), DEBUG_Z_FAIL);
}

// A full-screen triangle, for the count heatmap.
@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// Debug view of the stencil count. Drawn once per count k = 1, 2, ..., with
// the stencil test passing where the count is at least k, so each pixel
// adds this once per volume it lies inside.
@fragment
fn fs_count() -> @location(0) vec4<f32> {
    return vec4<f32>(0.35, 0.12, 0.03, 0.0);
}
