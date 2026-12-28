// Shows a texture's layers in a square on the left, and its mip levels in what's left of the screen.

struct Params {
    screen: vec2f,
    layers: u32,
    mip_levels: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var picture: texture_2d_array<f32>;
@group(0) @binding(2) var picture_sampler: sampler;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32(index & 1u), f32(index >> 1u));
    return vec4f(corner * 4.0 - 1.0, 0.0, 1.0);
}

struct Cell {
    index: u32,
    uv: vec2f,
    side: f32,
}

// The square cell that a pixel of an area is in, of `count` in as square a grid as fits. The index is past the end
// outside them all.
fn cell_at(position: vec2f, area: vec2f, count: u32) -> Cell {
    var columns = 1u;
    var side = 0.0;
    for (var tried = 1u; tried <= count; tried++) {
        let rows = (count + tried - 1u) / tried;
        let fits = floor(min(area.x / f32(tried), area.y / f32(rows)));
        if fits > side {
            side = fits;
            columns = tried;
        }
    }
    let cell = floor(position / side);
    let is_inside = all(cell >= vec2f(0.0)) && cell.x < f32(columns);
    let index = select(count, u32(cell.y) * columns + u32(cell.x), is_inside);
    // A gap of two pixels between them.
    let uv = (position - cell * side) / (side - 2.0);
    return Cell(select(index, count, any(uv > vec2f(1.0))), uv, side);
}

@fragment
fn fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let left = min(params.screen.y, params.screen.x * 0.7);
    var colour: vec4f;
    if position.x < left {
        let cell = cell_at(position.xy, vec2f(left, params.screen.y), params.layers);
        if cell.index >= params.layers {
            discard;
        }
        let level = max(log2(f32(textureDimensions(picture).x) / cell.side), 0.0);
        colour = textureSampleLevel(picture, picture_sampler, cell.uv, cell.index, level);
    } else {
        let area = vec2f(params.screen.x - left, params.screen.y);
        let cell = cell_at(position.xy - vec2f(left, 0.0), area, params.mip_levels);
        if cell.index >= params.mip_levels {
            discard;
        }
        colour = textureSampleLevel(picture, picture_sampler, cell.uv, 0, f32(cell.index));
    }
    let checker = (u32(position.x) / 16u + u32(position.y) / 16u) & 1u;
    let behind = vec3f(select(0.05, 0.2, checker == 1u));
    return vec4f(mix(behind, colour.rgb, colour.a), 1.0);
}
