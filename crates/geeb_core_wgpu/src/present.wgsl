// Draws GEEB's virtual framebuffer onto the surface.
//
// The framebuffer holds linear light. The fragment shader clamps it to
// [0, 1], since SDR can't show anything above paper white, then encodes it
// for the surface: through the surface's `*Srgb` format, so the hardware
// encodes on write, or with the sRGB curve here, where the surface is plain
// unorm (the web canvas). `TARGET_ENCODING` chooses, per pipeline.

/// Who encodes: one of the `TARGET_ENCODING_*` values below, set from the
/// present target's encoding when the pipeline is built.
override TARGET_ENCODING: u32;

/// The surface's format is `*Srgb`: write linear light, and the hardware
/// encodes.
const TARGET_ENCODING_SRGB_HW: u32 = 0;

/// The surface's format is plain unorm: encode here.
const TARGET_ENCODING_SRGB_SW: u32 = 1;

/// The cart's framebuffer.
@group(0) @binding(0) var framebuffer: texture_2d<f32>;

/// Clamped to the edge. For a fixed framebuffer it's nearest when magnifying
/// and linear when minifying: there's one mip level, so upscaling is nearest,
/// which is pixel-exact at integer scales, and downscaling below its size is
/// the bilinear fallback. For a window-sized one it's linear both ways.
@group(0) @binding(1) var framebuffer_sampler: sampler;

/// The full-screen triangle's vertex, with its framebuffer coordinate.
struct VertexOut {
    @builtin(position) position: vec4<f32>,

    /// The framebuffer coordinate, from (0, 0) at the top left to (1, 1) at
    /// the bottom right of the viewport.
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

/// Samples the framebuffer, clamps it, and encodes it if the surface doesn't.
@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let sample = textureSample(framebuffer, framebuffer_sampler, in.uv).rgb;
    var out = clamp(sample, vec3(0.0), vec3(1.0));
    if TARGET_ENCODING == TARGET_ENCODING_SRGB_SW {
        out = linear_to_srgb(out);
    }
    return vec4<f32>(out, 1.0);
}

/// Encodes linear light with the piecewise sRGB curve.
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3(0.0031308));
}
