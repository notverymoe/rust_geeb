// Draws GEEB's virtual framebuffer onto the surface.
//
// The framebuffer holds linear light, and the surface is a plain Unorm
// format, so the fragment shader clamps to [0, 1] and applies the sRGB
// encoding itself.

/// The cart's framebuffer, read texel by texel with no sampler.
@group(0) @binding(0) var framebuffer: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // Vertices 0, 1, 2 become (0, 0), (2, 0), (0, 2): one triangle that
    // covers the whole viewport, with no vertex buffer.
    let xy = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));

    var out: VertexOut;
    out.position = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let size = textureDimensions(framebuffer);
    let texel = min(vec2<u32>(in.uv * vec2<f32>(size)), size - 1u);
    let linear = clamp(textureLoad(framebuffer, texel, 0).rgb, vec3(0.0), vec3(1.0));
    return vec4<f32>(linear_to_srgb(linear), 1.0);
}

/// Encodes linear light with the piecewise sRGB curve.
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3(0.0031308));
}
