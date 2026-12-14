// Deferred lighting: each light shaded from the G-buffer, once per pixel.

struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
};

// `box_min.w` is the falloff radius: where the light reaches zero.
struct Light {
    position: vec4<f32>,
    colour: vec4<f32>,
    box_min: vec4<f32>,
    box_max: vec4<f32>,
};

// Whether the lights add up in their own `Rg11b10Ufloat` target, in linear
// BT.2020, rather than in the frame's linear BT.709.
override ACCUMULATE_BT2020: bool = false;

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var<uniform> light: Light;
@group(2) @binding(0) var albedo_texture: texture_2d<f32>;
@group(2) @binding(1) var normal_texture: texture_2d<f32>;
@group(2) @binding(2) var depth_texture: texture_depth_2d;
// The lights' own accumulation target, when they have one, read by the pass
// that adds it into the frame.
@group(3) @binding(0) var accumulation_texture: texture_2d<f32>;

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

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// How far past its box a light still reaches, in world units. The world
// position is rebuilt from depth, so it's only as exact as depth, and a
// surface lying on the box's boundary, as a ceiling over a shop lamp or a
// back wall does in the mall, would land inside or outside pixel by pixel,
// in stripes. Forward shading interpolates the position from the vertices,
// which lie on the boundary exactly. A centimetre keeps such surfaces in,
// and lets the light past its box by no more.
const BOX_SLACK: f32 = 0.01;

// One light where its stencil count is zero: Lambert with a smooth radial
// falloff to the light's radius, masked to the light's box. The mask is
// what makes the box a bound: the still volumes stop at the box, so a
// surface outside it is in none of them and would be lit unshadowed. Each pixel's
// world position is rebuilt from its depth, through the inverse of the
// camera's transform, at the pixel's centre, where the G-buffer pass
// sampled it. The light is shaded in BT.709, as the frame is, and turned to
// BT.2020 only on its way into a BT.2020 accumulation, so shading itself
// doesn't depend on where the lights add up: products of colours, as
// albedo times light, differ between bases, but sums don't. Light outside
// BT.2020 is clipped at 0 there.
@fragment
fn fs_shade(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let depth = textureLoad(depth_texture, pixel, 0);
    // Nothing was drawn here: the cleared depth is infinitely far.
    if depth <= 0.0 {
        return vec4<f32>(0.0);
    }
    let size = vec2<f32>(textureDimensions(depth_texture));
    let ndc = vec2<f32>(position.x / size.x * 2.0 - 1.0, 1.0 - position.y / size.y * 2.0);
    let clip = camera.inverse_view_proj * vec4<f32>(ndc, depth, 1.0);
    let world = clip.xyz / clip.w;
    let albedo = textureLoad(albedo_texture, pixel, 0).rgb;
    let normal = normalize(textureLoad(normal_texture, pixel, 0).xyz * 2.0 - 1.0);

    let to_light = light.position.xyz - world;
    let distance = length(to_light);
    let n_dot_l = max(dot(normal, to_light / distance), 0.0);
    let falloff = pow(clamp(1.0 - distance / light.box_min.w, 0.0, 1.0), 2.0);
    let inside = all(world >= light.box_min.xyz - BOX_SLACK) && all(world <= light.box_max.xyz + BOX_SLACK);
    let lit = albedo * light.colour.rgb * n_dot_l * falloff * select(0.0, 1.0, inside);

    if ACCUMULATE_BT2020 {
        return vec4<f32>(max(BT709_TO_BT2020 * lit, vec3<f32>(0.0)), 0.0);
    }
    return vec4<f32>(lit, 0.0);
}

// Adds the lights' BT.2020 accumulation into the frame, back in BT.709,
// where colours outside BT.709's gamut come back as negative components.
@fragment
fn fs_composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let light = textureLoad(accumulation_texture, vec2<i32>(position.xy), 0).rgb;
    return vec4<f32>(BT2020_TO_BT709 * light, 0.0);
}
