// Deferred lighting: each light shaded from the G-buffer, once per pixel,
// where its stencil count is zero and no trash pile stands between the
// pixel and the light. Also the trash piles' bake and half-resolution mask,
// and the pass adding the lights into the frame.
//
// Each `@vertex` or `@fragment` function is an entry point a pipeline
// names (`renderer/pipelines.rs`). Deferred shading is introduced in
// `renderer/mod.rs`, the stencil count in `volumes/mod.rs`, and the piles'
// distance fields and sphere tracing in `piles/mod.rs`.

struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
};

// `box_min.w` is the falloff radius: where the light reaches zero.
// `piles.x` is where the light's list of trash piles starts in
// `pile_lists`, and `piles.y` how many it holds.
struct Light {
    position: vec4<f32>,
    colour: vec4<f32>,
    box_min: vec4<f32>,
    box_max: vec4<f32>,
    piles: vec4<u32>,
};

// One trash pile, as `renderer/piles.rs` writes it: its bounds, grown by
// 1.25 blend radii, with the blend radius `k` in `min_k.w` and the mesh's
// distance from the surface in `max_eps.w`, then its range of
// `pile_spheres`, then padding. Then its baked field's place in
// `pile_atlas`: the world position of its slot's corner, with voxels per
// metre in `w`; the slot's base, in voxels; and how many voxels of the slot
// the field fills, then in `field_size.w` the base, where the sheet stops.
struct Pile {
    min_k: vec4<f32>,
    max_eps: vec4<f32>,
    first: u32,
    count: u32,
    padding: vec2<u32>,
    field_origin: vec4<f32>,
    field_base: vec4<f32>,
    field_size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var<uniform> light: Light;
// Every pile's spheres, as (centre, radius), which only the bake reads;
// every pile; every light's pile list, one after another.
@group(1) @binding(1) var<storage, read> pile_spheres: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> piles: array<Pile>;
@group(1) @binding(3) var<storage, read> pile_lists: array<u32>;
@group(2) @binding(0) var albedo_texture: texture_2d<f32>;
@group(2) @binding(1) var normal_texture: texture_2d<f32>;
@group(2) @binding(2) var depth_texture: texture_depth_2d;
// The surface's normal before normal mapping, which the pile test steps off
// the surface along.
@group(2) @binding(3) var geometry_texture: texture_2d<f32>;
// Every pile's field, baked, each in its own slot, read trilinearly; and a
// light's half-resolution pile shadow mask, visibility then depth.
@group(3) @binding(0) var pile_atlas: texture_3d<f32>;
@group(3) @binding(1) var pile_sampler: sampler;
@group(3) @binding(2) var pile_mask: texture_2d<f32>;
// The lights' own accumulation target, read by the pass that adds it into
// the frame.
@group(3) @binding(3) var accumulation_texture: texture_2d<f32>;

// Linear BT.709 to linear BT.2020 and back (ITU-R BT.2087), as columns.
// Every colour a display can show is non-negative in BT.2020, so an
// unsigned target holds it there.
const BT709_TO_BT2020 = mat3x3<f32>(
    vec3<f32>(0.6274, 0.0691, 0.0164),
    vec3<f32>(0.3293, 0.9195, 0.0880),
    vec3<f32>(0.0433, 0.0114, 0.8956),
);
const BT2020_TO_BT709 = mat3x3<f32>(
    vec3<f32>(1.6605, -0.1246, -0.0182),
    vec3<f32>(-0.5876, 1.1329, -0.1006),
    vec3<f32>(-0.0728, -0.0083, 1.1187),
);

// Corner `index` of a triangle covering the screen.
fn fullscreen(index: u32) -> vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return fullscreen(index);
}

// The light's box, grown past its slack, wound counter-clockwise from
// outside: shading only the pixels its faces cover, rather than its whole
// screen rectangle, skips surfaces that can't lie inside it.
@vertex
fn vs_box(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return camera.view_proj * vec4<f32>(position, 1.0);
}

// Trash piles: whether the segment from a shaded point to the light passes
// through any pile in the light's list. A pile is a sheet draped over its
// spheres, and its field (`piles/pile.rs`) never overstates the distance to
// its surface, so a march stepping by it never passes through the surface.
// The field is baked into `pile_atlas` whenever the pile changes
// (`fs_bake`), so each step reads it with one trilinear fetch:
//
// 1. A segment missing the pile's grown bounds misses the pile.
// 2. Otherwise march from where it enters them to where it leaves, stepping
//    by the field, until the field nears zero (shadowed) or the ball the
//    field clears reaches the end (lit).
//
// Trilinear reads can overstate the field a little, which would shrink
// shadows, so each read is lessened (`pile_texture_field`), and the test
// starts half a voxel further off the surface.
const PILE_TEXTURE_SAFETY: f32 = 0.9;
// `SLOPE` in `piles/pile.rs`.
const DRAPE_SLOPE: f32 = 1.2;

// The distance from `p` to `sphere`'s solid: the sphere and its cone. The
// solid is convex: past the circle where the cone's side touches the
// sphere, the side is nearest.
fn solid_distance(p: vec3<f32>, sphere: vec4<f32>) -> f32 {
    let q = vec2<f32>(length(p.xy - sphere.xy), p.z - sphere.z);
    let lift = sqrt(1.0 + DRAPE_SLOPE * DRAPE_SLOPE);
    let n = vec2<f32>(DRAPE_SLOPE, 1.0) / lift;
    let t = vec2<f32>(1.0, -DRAPE_SLOPE) / lift;
    return select(length(q), dot(q, n), dot(q, t) > 0.0) - sphere.w;
}

// Set per pipeline, from `SHADOWS_PILE_RES`: whether pile shadows are found
// at half resolution, in a pass of their own per light (`fs_pile_mask`),
// which the shading upsamples, rather than per pixel as it shades.
override PILE_HALF: bool = false;

// Set per pipeline, from `SHADOWS_PILE_VIEW`: 0, the lit scene; 1, each
// tested pixel's march steps as a heat ramp; 2, how each was decided: dark
// missing every pile's bounds, yellow marched, magenta at the step cap; 3,
// the step cap alone.
override PILE_VIEW: u32 = 0u;

// 48 left segments skimming creases out of steps, in lit cracks across
// shadows that swept along walls as lights moved; 128 costs 10–20% more.
const PILE_MAX_STEPS: u32 = 128u;
// How far past the field's value each march step reaches, while the
// over-relaxation holds; 1 is plain sphere tracing.
const PILE_OMEGA: f32 = 1.3;
// The march ends on a hit below this, and steps at least this far, in
// metres.
const PILE_EPS_HIT: f32 = 1.0 / 1024.0;
const PILE_EPS_MIN: f32 = 1.0 / 1024.0;

// How a pixel's pile test was decided, for `PILE_VIEW`.
const CLASS_BOUNDS: u32 = 0u;
const CLASS_MARCHED: u32 = 1u;
const CLASS_CAPPED: u32 = 2u;

// What one pile's test found, and how.
struct PileTrace {
    shadowed: bool,
    steps: u32,
    kind: u32,
};

// The quadratic polynomial smooth minimum: at most min(a, b), at least
// that less k / 4. `smin` in `piles/pile.rs`.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

// 1 / dir, for `segment_box`. A zero component would divide by zero; a tiny
// one keeps the slab test's answer.
fn inverse_direction(dir: vec3<f32>) -> vec3<f32> {
    return 1.0 / select(dir, vec3<f32>(1e-20), abs(dir) < vec3<f32>(1e-20));
}

// Where the segment o + t × dir, t in 0..1, enters and leaves the box from
// `lo` to `hi`, clamped to the segment, or (1, 0) on a miss, with `inv`
// from `inverse_direction`.
fn segment_box(o: vec3<f32>, inv: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> vec2<f32> {
    let a = (lo - o) * inv;
    let b = (hi - o) * inv;
    let near = max(max(min(a.x, b.x), min(a.y, b.y)), min(a.z, b.z));
    let far = min(min(max(a.x, b.x), max(a.y, b.y)), max(a.z, b.z));
    let span = vec2<f32>(max(near, 0.0), min(far, 1.0));
    return select(vec2<f32>(1.0, 0.0), span, span.x <= span.y);
}

// The pile's field at `p`, over every sphere: the smooth minimum of the two
// nearest solids' distances, clipped at the base. A plain loop with no
// early exit, so neighbouring pixels stay together.
fn pile_field(p: vec3<f32>, pile: Pile) -> f32 {
    var d1 = 1e30;
    var d2 = 1e30;
    for (var i = 0u; i < pile.count; i++) {
        let d = solid_distance(p, pile_spheres[pile.first + i]);
        d2 = min(d2, max(d1, d));
        d1 = min(d1, d);
    }
    return max(smin(d1, d2, pile.min_k.w), pile.field_size.w - p.z);
}

// The pile's baked field at `p`, read trilinearly from its slot of the
// atlas, clamped inside the slot, less an eighth of a voxel, and scaled by
// `PILE_TEXTURE_SAFETY`. Trilinear reads of a distance overstate it over
// convex parts, which shrinks shadows; the eighth wins most of that back,
// and a quarter overshot, against an exact test on the spheres.
// Voxel i holds the field at the slot's corner plus i + 0.5 voxels.
fn pile_texture_field(p: vec3<f32>, pile: Pile) -> f32 {
    let voxel = (p - pile.field_origin.xyz) * pile.field_origin.w;
    let inside = clamp(voxel, vec3<f32>(0.5), pile.field_size.xyz - 0.5);
    let uvw = (pile.field_base.xyz + inside) / vec3<f32>(textureDimensions(pile_atlas));
    return (textureSampleLevel(pile_atlas, pile_sampler, uvw, 0.0).r - 0.125 / pile.field_origin.w) * PILE_TEXTURE_SAFETY;
}

// Marches o + t × dir from `t0` to `t1`, stepping by the field, over-relaxed
// (Keinert et al., "Enhanced Sphere Tracing", 2014): each step is
// `PILE_OMEGA` times the field, as long as the balls the field clears about
// the last accepted point and the new one still meet, covering the step
// between them. Where they don't, it goes back and takes the plain step,
// and stays plain from there. No step passes the end, so a point landing
// inside the pile is a hit either way: it lies on the segment. Distances
// along the segment are in metres.
fn pile_march(o: vec3<f32>, dir: vec3<f32>, pile: Pile, t0: f32, t1: f32, trace: ptr<function, PileTrace>) {
    let length_m = length(dir);
    let end = t1 * length_m;
    var s = t0 * length_m;
    var omega = PILE_OMEGA;
    var accepted_s = s;
    var accepted_f = 0.0;
    for (var step = 0u; step < PILE_MAX_STEPS; step++) {
        let f = pile_texture_field(o + dir * (s / length_m), pile);
        (*trace).steps += 1u;
        if f < PILE_EPS_HIT {
            (*trace).shadowed = true;
            (*trace).kind = CLASS_MARCHED;
            return;
        }
        if accepted_f + f < s - accepted_s {
            s = accepted_s + accepted_f;
            omega = 1.0;
            continue;
        }
        accepted_s = s;
        accepted_f = f;
        // The ball about this point reaches the interval's end: nothing
        // left can block.
        if s + f >= end {
            (*trace).kind = CLASS_MARCHED;
            return;
        }
        s = min(s + max(omega * f, PILE_EPS_MIN), end);
    }
    // Out of steps, which a segment reaches skimming a crease between two
    // lobes, the field small all along it: counted as lit. Such segments
    // miss as often as they hit; counted as shadowed, they drew dark arcs
    // across lit walls instead.
    (*trace).kind = CLASS_CAPPED;
}

// Pile `index`'s test for the segment from `world`, stepped off its
// surface along the geometric normal `geometry` by twice the pile's mesh
// error and half a voxel more, to the light at `to`.
fn pile_test(index: u32, world: vec3<f32>, geometry: vec3<f32>, to: vec3<f32>) -> PileTrace {
    var trace = PileTrace(false, 0u, CLASS_BOUNDS);
    let pile = piles[index];
    let voxel = 0.5 / pile.field_origin.w;
    let o = world + geometry * (2.0 * max(pile.max_eps.w, PILE_EPS_HIT) + voxel);
    let dir = to - o;
    let span = segment_box(o, inverse_direction(dir), pile.min_k.xyz, pile.max_eps.xyz);
    if span.x > span.y {
        return trace;
    }
    pile_march(o, dir, pile, span.x, span.y, &trace);
    return trace;
}

// How far past its box a light still reaches, in world units. The world
// position is rebuilt from depth, so it's only as exact as depth, and a
// surface lying on the box's boundary, as a ceiling over a shop lamp or a
// back wall does in the mall, would land inside or outside pixel by pixel,
// in stripes. Forward shading interpolates the position from the vertices,
// which lie on the boundary exactly. A centimetre keeps such surfaces in,
// and lets the light past its box by no more.
const BOX_SLACK: f32 = 0.01;

// A G-buffer pixel as the lighting sees it: its depth, 0 where nothing was
// drawn; where it is in the world; and how much of the light reaches it
// before shadowing, 0 outside the light's box or falloff, or facing away.
struct Surface {
    depth: f32,
    world: vec3<f32>,
    amount: f32,
};

// The G-buffer at `pixel`, and the light's Lambert term with a smooth
// radial falloff to the light's radius, masked to the light's box. The
// mask is what makes the box a bound: the still volumes stop at the box,
// so a surface outside it is in none of them and would be lit unshadowed.
// The world position is rebuilt from depth, through the inverse of the
// camera's transform, at the pixel's centre, where the G-buffer pass
// sampled it.
fn surface_at(pixel: vec2<i32>) -> Surface {
    var surface = Surface(textureLoad(depth_texture, pixel, 0), vec3<f32>(0.0), 0.0);
    // Nothing was drawn here: the cleared depth is infinitely far.
    if surface.depth <= 0.0 {
        return surface;
    }
    let size = vec2<f32>(textureDimensions(depth_texture));
    let centre = vec2<f32>(pixel) + 0.5;
    let ndc = vec2<f32>(centre.x / size.x * 2.0 - 1.0, 1.0 - centre.y / size.y * 2.0);
    let clip = camera.inverse_view_proj * vec4<f32>(ndc, surface.depth, 1.0);
    surface.world = clip.xyz / clip.w;
    let normal = normalize(textureLoad(normal_texture, pixel, 0).xyz * 2.0 - 1.0);
    let to_light = light.position.xyz - surface.world;
    let distance = length(to_light);
    let n_dot_l = max(dot(normal, to_light / distance), 0.0);
    let falloff = pow(clamp(1.0 - distance / light.box_min.w, 0.0, 1.0), 2.0);
    let inside = all(surface.world >= light.box_min.xyz - BOX_SLACK)
        && all(surface.world <= light.box_max.xyz + BOX_SLACK);
    surface.amount = n_dot_l * falloff * select(0.0, 1.0, inside);
    return surface;
}

// Every pile in the light's list against the segment from the surface at
// `pixel`, at `world`, to the light: the first that blocks it ends the test.
// Returns whether one did, with the steps marched and the furthest the
// tests got, for the debug views.
fn piles_block(pixel: vec2<i32>, world: vec3<f32>) -> PileTrace {
    let geometry = normalize(textureLoad(geometry_texture, pixel, 0).xyz * 2.0 - 1.0);
    var total = PileTrace(false, 0u, CLASS_BOUNDS);
    for (var i = 0u; i < light.piles.y; i++) {
        let trace = pile_test(pile_lists[light.piles.x + i], world, geometry, light.position.xyz);
        total.steps += trace.steps;
        total.kind = max(total.kind, trace.kind);
        if trace.shadowed {
            total.shadowed = true;
            break;
        }
    }
    return total;
}

// The half-resolution pile shadow mask at full-resolution `pixel`, of
// depth `depth`: of the 3×3 mask texels about it, the one whose depth is
// nearest its own, measured in view distance, nearer texels winning ties.
// Each texel holds the answer for its 2×2 block's top-left pixel.
fn upsampled_visibility(pixel: vec2<i32>, depth: f32) -> f32 {
    let centre = pixel / 2;
    let last = vec2<i32>(textureDimensions(pile_mask)) - 1;
    var best = 1.0;
    var best_error = 1e30;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let texel = clamp(centre + vec2<i32>(dx, dy), vec2<i32>(0), last);
            let mask = textureLoad(pile_mask, texel, 0).xy;
            // With reversed Z and an infinite far plane, view distance
            // runs as 1 / depth.
            let error = abs(1.0 / max(mask.y, 1e-12) - 1.0 / depth) + 1e-3 * f32(dx * dx + dy * dy);
            if error < best_error {
                best_error = error;
                best = mask.x;
            }
        }
    }
    return best;
}

// One light where its stencil count is zero. The light is shaded in
// BT.709, as the frame is, and turned to BT.2020 only on its way into the
// lights' `Rg11b10Ufloat` accumulation: products of colours, as albedo
// times light, differ between bases, but sums don't. Light outside BT.2020
// is clipped at 0 there.
@fragment
fn fs_shade(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let surface = surface_at(pixel);
    // The cheap rejections first: nothing to shadow where nothing is lit.
    if surface.depth <= 0.0 || surface.amount <= 0.0 {
        return vec4<f32>(0.0);
    }

    // Trash piles between the point and the light, found here or, at half
    // resolution, by the light's mask pass.
    if light.piles.y > 0u {
        if PILE_HALF {
            if upsampled_visibility(pixel, surface.depth) < 0.5 {
                return vec4<f32>(0.0);
            }
        } else {
            let trace = piles_block(pixel, surface.world);
            if PILE_VIEW == 1u {
                let heat = f32(trace.steps) / f32(PILE_MAX_STEPS);
                return vec4<f32>(heat, heat * 0.25, 0.0, 0.0) * 0.5;
            }
            if PILE_VIEW == 2u {
                var colours = array<vec3<f32>, 3>(
                    vec3<f32>(0.0),
                    vec3<f32>(0.5, 0.4, 0.0),
                    vec3<f32>(0.8, 0.0, 0.8),
                );
                return vec4<f32>(colours[trace.kind], 0.0);
            }
            if PILE_VIEW == 3u {
                return vec4<f32>(select(vec3<f32>(0.0), vec3<f32>(0.8, 0.0, 0.8), trace.kind == CLASS_CAPPED), 0.0);
            }
            if trace.shadowed {
                return vec4<f32>(0.0);
            }
        }
    }

    let albedo = textureLoad(albedo_texture, pixel, 0).rgb;
    let lit = albedo * light.colour.rgb * surface.amount;
    return vec4<f32>(max(BT709_TO_BT2020 * lit, vec3<f32>(0.0)), 0.0);
}

// A light's half-resolution pile shadow mask: per 2×2 block, its top-left
// pixel's answer, 1 lit and 0 shadowed, beside that pixel's depth. Pixels
// the light doesn't reach aren't tested: they count as lit, at depth 0, so
// far that upsampling only picks one where no texel nearby was tested.
@fragment
fn fs_pile_mask(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(depth_texture));
    let pixel = min(vec2<i32>(position.xy) * 2, size - 1);
    let surface = surface_at(pixel);
    if surface.depth <= 0.0 || surface.amount <= 0.0 {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    let trace = piles_block(pixel, surface.world);
    return vec4<f32>(select(1.0, 0.0, trace.shadowed), surface.depth, 0.0, 0.0);
}

// Baking a pile's field: one slice of its slot a draw, the instance index
// carrying the pile, times 1024, plus the slice.
struct BakeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) instance: u32,
};

@vertex
fn vs_bake(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> BakeOut {
    return BakeOut(fullscreen(index), instance);
}

// The field over every sphere of the pile at this voxel's centre. The pass
// draws only the slot's rectangle, so each fragment is one voxel of it.
@fragment
fn fs_bake(in: BakeOut) -> @location(0) vec4<f32> {
    let pile = piles[in.instance >> 10u];
    let slice = f32(in.instance & 1023u);
    let voxel = vec3<f32>(in.position.xy - pile.field_base.xy, slice + 0.5);
    let p = pile.field_origin.xyz + voxel / pile.field_origin.w;
    return vec4<f32>(pile_field(p, pile), 0.0, 0.0, 0.0);
}

// Adds the lights' BT.2020 accumulation into the frame, back in BT.709,
// where colours outside BT.709's gamut come back as negative components.
@fragment
fn fs_composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let light = textureLoad(accumulation_texture, vec2<i32>(position.xy), 0).rgb;
    return vec4<f32>(BT2020_TO_BT709 * light, 0.0);
}
