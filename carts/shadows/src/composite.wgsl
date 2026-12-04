// Adds one light's scratch target into the frame. The scratch target is
// written with replace blending, so a pixel covered by two overlapping faces
// holds one light value, not two.

@group(0) @binding(0) var scratch: texture_2d<f32>;
@group(0) @binding(1) var scratch_ms: texture_multisampled_2d<f32>;

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_composite(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(scratch, vec2<i32>(position.xy), 0);
}

// With MSAA, reading `sample_index` runs this once per sample, so each
// sample of the frame receives the matching sample of the scratch target.
@fragment
fn fs_composite_ms(
    @builtin(position) position: vec4<f32>,
    @builtin(sample_index) sample: u32,
) -> @location(0) vec4<f32> {
    return textureLoad(scratch_ms, vec2<i32>(position.xy), i32(sample));
}
