// Scene shaders, shared by every scene pipeline.
//
// Positions are `@invariant`. The base pass, the light pass and the edge
// overlay are separate pipelines, compiled separately, and the last two
// test depth `Equal` against what the base pass wrote. Without `@invariant`
// a compiler may evaluate the same transform slightly differently in each,
// and `Equal` would fail on scattered pixels.

struct Camera {
    view_proj: mat4x4<f32>,
};

// `box_min.w` is the falloff radius: where the light reaches zero.
struct Light {
    position: vec4<f32>,
    colour: vec4<f32>,
    box_min: vec4<f32>,
    box_max: vec4<f32>,
};

// Set from `CHECKERBOARD` in renderer.rs when each pipeline is created.
override CHECKERBOARD: bool = false;

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var<uniform> light: Light;

// The material every surface wears (material.rs).
@group(2) @binding(0) var material_colour: texture_2d<f32>;
@group(2) @binding(1) var material_normal: texture_2d<f32>;
@group(2) @binding(2) var material_sampler: sampler;

struct SurfaceOut {
    @invariant @builtin(position) clip: vec4<f32>,
    // At the centroid: with MSAA, a pixel the triangle only partly covers
    // is shaded once, and at the pixel's centre its position can lie past
    // the triangle's edge, outside the scene and the light's box, which
    // masks the light off. The centroid lies on the triangle.
    @location(0) @interpolate(perspective, centroid) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // x: 0 along the polygon side opposite the fan's centre, 1 at the
    // centre. y: 0 and 1 at that side's two corners.
    @location(3) edge: vec2<f32>,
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
    out.world = position;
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

struct Surface {
    albedo: vec3<f32>,
    normal: vec3<f32>,
};

// The normal map's bend at a point, in the surface's frame. The map holds x
// and y, and z follows from them, since a normal is a unit long and never
// points into the surface.
fn normal_map(uv: vec2<f32>) -> vec3<f32> {
    let xy = textureSample(material_normal, material_sampler, uv).xy * 2.0 - 1.0;
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

// The surface's material at a point: albedo from the colour map, and the
// face's normal bent by the normal map. Shared by the base and light
// passes so they agree.
fn surface(in: SurfaceOut) -> Surface {
    let colour = textureSample(material_colour, material_sampler, in.uv).rgb;
    let bump = normal_map(in.uv);
    let squares = mix(0.85, 1.0, checker(in.uv));
    let albedo = colour * select(1.0, squares, CHECKERBOARD);
    return Surface(albedo, normalize(paraxial_frame(normalize(in.normal)) * bump));
}

// Base pass: lays depth and writes the ambient floor.
@fragment
fn fs_ambient(in: SurfaceOut) -> @location(0) vec4<f32> {
    let ambient = vec3<f32>(0.007, 0.007, 0.0105);
    return vec4<f32>(surface(in).albedo * ambient, 1.0);
}

// How far past its box a light still reaches, in world units. A surface
// lying on the box's boundary, as a ceiling over a shop lamp or a back wall
// does in the mall, has its position interpolated from vertices exactly on
// the boundary, but rounding puts each pixel's a hair either side, and the
// light drops out in specks. A centimetre keeps such surfaces in, and lets
// the light past its box by no more.
const BOX_SLACK: f32 = 0.01;

// Light pass: Lambert on the bent normal with a smooth radial falloff to
// the light's radius, masked to the light box.
//
// The mask is what makes the box a bound. Shadow volumes stop at the box,
// so a surface outside it is counted in no volume and would be lit
// unshadowed; the light must not reach it.
//
// The bent normal can't light a face turned away from the light. Its
// brush's own volume holds it, behind every lit face and inside every side
// plane, so its count is never zero and this pass never runs there.
@fragment
fn fs_light(in: SurfaceOut) -> @location(0) vec4<f32> {
    let material = surface(in);
    let to_light = light.position.xyz - in.world;
    let distance = length(to_light);
    let n_dot_l = max(dot(material.normal, to_light / distance), 0.0);

    let falloff = pow(clamp(1.0 - distance / light.box_min.w, 0.0, 1.0), 2.0);

    let inside = all(in.world >= light.box_min.xyz - BOX_SLACK) && all(in.world <= light.box_max.xyz + BOX_SLACK);
    let lit = material.albedo * light.colour.rgb * n_dot_l * falloff * select(0.0, 1.0, inside);
    return vec4<f32>(lit, 0.0);
}

// Debug edge overlay: the surfaces drawn again, depth `Equal` against the
// base pass, darkening a line about a pixel wide inside each polygon side,
// broken for a pixel or so at every corner, inserted ones included.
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

// Shadow volumes only touch stencil; positions use the same transform.
@vertex
fn vs_volume(@location(0) position: vec3<f32>) -> @invariant @builtin(position) vec4<f32> {
    return camera.view_proj * vec4<f32>(position, 1.0);
}

// Stencil-only pipelines still need a fragment stage, because their pass
// has a colour attachment (a wgpu rule); their colour write mask is empty.
@fragment
fn fs_none() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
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
