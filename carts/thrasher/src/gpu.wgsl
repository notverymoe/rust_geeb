// Keeps the GPU busy: every pixel runs a loop as long as it's asked for.

struct Load {
    background: vec4f,
    iterations: u32,
}

@group(0) @binding(0) var<uniform> load: Load;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    return vec4f(corner * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    var value = position.x * 0.01 + position.y * 0.02;
    for (var i = 0u; i < load.iterations; i++) {
        value = fract(sin(value) * 43758.5);
    }
    // It has to show, or the loop could be left out.
    return load.background + vec4f(value * 0.02);
}
