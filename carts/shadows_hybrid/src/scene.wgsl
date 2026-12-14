// Scene shaders: the G-buffer pass, the shadow volumes, and the debug views.
// The lighting reads the G-buffer in `deferred.wgsl`.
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

// Set from `CHECKERBOARD` in renderer.rs when each pipeline is created.
override CHECKERBOARD: bool = false;

@group(0) @binding(0) var<uniform> camera: Camera;

// The material every surface wears (material.rs), read by the G-buffer
// pass only.
@group(1) @binding(0) var material_colour: texture_2d<f32>;
@group(1) @binding(1) var material_normal: texture_2d<f32>;
@group(1) @binding(2) var material_sampler: sampler;

struct SurfaceOut {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // x: 0 along the polygon side opposite the fan's centre, 1 at the
    // centre. y: 0 and 1 at that side's two corners.
    @location(2) edge: vec2<f32>,
};

@vertex
fn vs_surface(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) edge: vec2<f32>,
) -> SurfaceOut {
    var out: SurfaceOut;
    out.clip = camera.view_proj * vec4<f32>(position, 1.0);
    out.normal = normal;
    out.uv = uv;
    out.edge = edge;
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
// projection (`planar_uv` in texture.rs): the face's dominant axis is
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
        u_axis = vec3<f32>(0.0, 0.0, 1.0);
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

// The G-buffer pass's targets. The frame gets the ambient floor, so the
// lights add onto it.
struct GBuffer {
    @location(0) frame: vec4<f32>,
    // In an sRGB target: 8 bits are plenty for a colour no brighter than 1.
    @location(1) albedo: vec4<f32>,
    // Mapped from -1..1 to 0..1, in a 10-bit target.
    @location(2) normal: vec4<f32>,
};

// G-buffer pass: lays depth, writes the surface for the lighting to read,
// albedo from the colour map and the face's normal bent by the normal map,
// and writes the ambient floor.
@fragment
fn fs_gbuffer(in: SurfaceOut) -> GBuffer {
    let squares = mix(0.85, 1.0, checker(in.uv));
    let colour = textureSample(material_colour, material_sampler, in.uv).rgb * select(1.0, squares, CHECKERBOARD);
    let bump = textureSample(material_normal, material_sampler, in.uv).xyz * 2.0 - 1.0;
    let normal = normalize(paraxial_frame(normalize(in.normal)) * bump);
    let ambient = vec3<f32>(0.007, 0.007, 0.0105);
    var out: GBuffer;
    out.frame = vec4<f32>(colour * ambient, 1.0);
    out.albedo = vec4<f32>(colour, 1.0);
    out.normal = vec4<f32>(normal * 0.5 + 0.5, 0.0);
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
