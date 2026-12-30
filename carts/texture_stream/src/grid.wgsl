// A grid of textures, one to a cell, each showing an eighth of its width, so its finest detail is large enough to see.

struct VertexOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) tint: vec3f,
}

const GRID = vec2f(12.0, 8.0);

// How much of a texture's width a cell shows, and where from.
const SHOWN = 0.125;
const FROM = 0.3;

@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var picture_sampler: sampler;

@vertex
fn vertex(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> VertexOut {
    let corner = vec2f(f32(vertex & 1u), f32(vertex >> 1u));
    let cell = vec2f(f32(index % 12u), f32(index / 12u));
    // With a gap between cells.
    let place = (cell + 0.02 + corner * 0.96) / GRID;
    let hue = f32(index) * 2.4;

    var out: VertexOut;
    out.position = vec4f(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0);
    out.uv = corner;
    out.tint = 0.6 + 0.4 * cos(hue + vec3f(0.0, 2.1, 4.2));
    return out;
}

@fragment
fn fragment(in: VertexOut) -> @location(0) vec4f {
    // The view starts at the largest level that's there, so this is how far the texture has got.
    let side = f32(textureDimensions(picture).x);
    let texel = fwidth(in.uv.x);
    let level = max(log2(side * texel * SHOWN), 0.0);
    let colour = textureSampleLevel(picture, picture_sampler, FROM + in.uv * SHOWN, level).rgb;
    return vec4f(colour * in.tint, 1.0);
}
