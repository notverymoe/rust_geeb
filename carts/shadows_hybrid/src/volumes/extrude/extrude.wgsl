// Shadow volumes, extruded every frame for whatever moves: every mover for
// every light, and every brush for a moving light. A still brush's volume
// for a still light is built on the CPU, once.
//
// The construction, and the buffers' layout, are described in
// `volumes/extrude/mod.rs`, which also introduces workgroups, barriers,
// atomics, indirect draws and points at infinity.
//
// One workgroup builds one brush's volume for one light, as triangles
// indexing the volume vertex buffer, appended to one of the light's four
// indirect draws: front caps or the rest, counted with z-pass or z-fail.
// It runs in four steps, with a barrier between each:
//
// 1. Classify the brush's faces as lit or unlit, into workgroup memory.
// 2. Write each unlit face's far corners, and claim each face's and edge's
//    share of the workgroup's indices.
// 3. One invocation reserves the workgroup's indices in the light's draws.
// 4. Write the indices.
//
// Every invocation reads the same lit flags, so every part agrees on the
// silhouette, and every triangle reads the same far vertex for a corner:
// the volume is closed by construction.

// Set from volumes/still.rs when the pipeline is created.
override SIDE_TILT: f32;
override MITER_LIMIT: f32;

// Must match volumes/extrude/mod.rs.
const WORKGROUP_SIZE: u32 = 64u;
const MAX_FACES: u32 = 64u;
const MAX_EDGES: u32 = 192u;
const MAX_LIGHTS: u32 = 64u;
const MAX_PLANES: u32 = 16u;

// How far in front of a face's plane the light must be for the face to
// count as lit, in world units: a few f32 steps at the scene's scale, so a
// light lying in a face's plane, as grid-snapped maps make likely, leaves
// the face unlit however the dot product rounds. Which way a face the
// light only grazes goes doesn't matter for closedness, since every step
// reads the same flags.
const LIT_MARGIN: f32 = 1e-5;

// The furthest an unlit face's back-cap plane is placed, as a multiple of
// the vertex's own distance from the light. A face nearly in line with the
// light would need its corners almost infinitely far, so past this a far
// corner goes to infinity instead, as a point with `w` = 0. That's still
// beyond the reach, and the stitches between it and its neighbours still
// lie along the rays through their shared corners.
const FAR_LIMIT: f32 = 256.0;

// A reservation that found no room. A light's capacities are sums of the
// most of every brush it builds for, so it can't happen; it guards the
// other regions anyway.
const NO_ROOM: u32 = 0xffffffffu;

struct Caster {
    // xyz: the brush's centroid, w: the radius of a sphere about it holding
    // the brush.
    sphere: vec4<f32>,
    bounds_min: vec4<f32>,
    bounds_max: vec4<f32>,
    // x: its first face in `faces`, y: how many, z: its first edge in
    // `edges`, w: how many.
    topology: vec4<u32>,
    // x: its first vertex in `vertices`, y: how many, z: its first face
    // centre in `vertices`, w: 1 if it's a mover.
    vertices: vec4<u32>,
};

struct Face {
    // The plane through the welded corners, as drawn: xyz the outward
    // normal, w the distance from the origin.
    plane: vec4<f32>,
    // x: its first corner in `corners`, y: how many.
    corners: vec4<u32>,
};

struct Edge {
    // x, y: its vertices within its brush; z, w: its faces within its
    // brush. Face z walks it from x to y, face w from y to x.
    ends: vec4<u32>,
    // Where in `corners` each vertex is in each face: x for x in z, y for
    // y in z, z for x in w, w for y in w. Far vertices are kept per corner.
    corners: vec4<u32>,
};

struct Light {
    position: vec4<f32>,
    box_min: vec4<f32>,
    box_max: vec4<f32>,
    // x: how many of `planes` are in use, y: 1 if the light moves, z: its
    // index capacity for caps in each counting's region, w: for the rest.
    // A still light's covers only the movers.
    plane_count: vec4<u32>,
    // The region where a volume could break z-pass (`z_fail_region` in
    // volumes/still.rs): xyz an outward normal, w the distance from the origin.
    planes: array<vec4<f32>, MAX_PLANES>,
};

struct Frame {
    eye: vec4<f32>,
    // x: where the far vertices start in `vertices`, y: how many each
    // light has.
    sizes: vec4<u32>,
    lights: array<Light, MAX_LIGHTS>,
};

// wgpu's indexed indirect draw arguments.
struct Draw {
    index_count: atomic<u32>,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
};

@group(0) @binding(0) var<storage, read> casters: array<Caster>;
@group(0) @binding(1) var<storage, read> faces: array<Face>;
// Each face's corners, counter-clockwise seen from outside, as vertex
// indices within its brush.
@group(0) @binding(2) var<storage, read> corners: array<u32>;
@group(0) @binding(3) var<storage, read> edges: array<Edge>;
@group(0) @binding(4) var<uniform> frame: Frame;
// Brushes' own vertices and face centres (w = 1), then each light's far
// vertices, one per corner, which this shader writes.
@group(0) @binding(5) var<storage, read_write> vertices: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> indices: array<u32>;
// Per light: caps with z-pass, the rest with z-pass, caps with z-fail, the
// rest with z-fail. Their counts start at zero each frame.
@group(0) @binding(7) var<storage, read_write> draws: array<Draw>;

// 1 where the face is lit, by face within the brush.
var<workgroup> lit: array<u32, MAX_FACES>;
// Where each face's and each edge's indices start, within the workgroup's
// caps or the rest.
var<workgroup> face_offset: array<u32, MAX_FACES>;
var<workgroup> edge_offset: array<u32, MAX_EDGES>;
var<workgroup> cap_total: atomic<u32>;
var<workgroup> side_total: atomic<u32>;
// The two totals, read once every claim is in.
var<workgroup> totals: vec2<u32>;
// Where the workgroup's caps and the rest start in `indices`.
var<workgroup> bases: vec2<u32>;

fn is_lit(face: u32) -> bool {
    return lit[face] != 0u;
}

// The unit normal of the plane through an edge and the light, pointing
// away from the brush, or zero when the light is in line with the edge.
fn side_normal(caster: Caster, edge: Edge, light: vec3<f32>) -> vec3<f32> {
    let a = vertices[caster.vertices.x + edge.ends.x].xyz;
    let b = vertices[caster.vertices.x + edge.ends.y].xyz;
    let normal = cross(b - a, light - a);
    let size = length(normal);
    if size <= 1e-6 * distance(a, b) * distance(a, light) {
        return vec3<f32>(0.0);
    }
    let outward = select(normal, -normal, dot(normal, caster.sphere.xyz - a) > 0.0);
    return outward / size;
}

// The direction vertex `vertex` is pushed away from the light in. On the
// silhouette it's turned out by the miter of its silhouette edges' side
// normals, so both side faces there turn outward by about `SIDE_TILT`
// (volumes/still.rs). Every far corner of the vertex lies along it.
fn away(caster: Caster, vertex: u32, light: vec3<f32>) -> vec3<f32> {
    let direction = normalize(vertices[caster.vertices.x + vertex].xyz - light);
    var normals: array<vec3<f32>, 2>;
    var count = 0u;
    var sum = vec3<f32>(0.0);
    for (var e = 0u; e < caster.topology.w; e += 1u) {
        let edge = edges[caster.topology.z + e];
        let touches = edge.ends.x == vertex || edge.ends.y == vertex;
        if !touches || is_lit(edge.ends.z) == is_lit(edge.ends.w) {
            continue;
        }
        let normal = side_normal(caster, edge, light);
        if all(normal == vec3<f32>(0.0)) {
            continue;
        }
        if count < 2u {
            normals[count] = normal;
        }
        sum += normal;
        count += 1u;
    }

    var push = vec3<f32>(0.0);
    if count == 2u {
        // The miter: `push . n` is 1 for both normals. Bevelled where the
        // silhouette turns so sharply that it would grow past the limit.
        let bevel = 2.0 / (MITER_LIMIT * MITER_LIMIT);
        push = (normals[0] + normals[1]) / max(1.0 + dot(normals[0], normals[1]), bevel);
    } else if count > 0u && dot(sum, sum) > 0.0 {
        // One usable edge, its neighbour in line with the light, or a
        // degenerate silhouette: push straight out.
        push = normalize(sum);
    }
    return direction + SIDE_TILT * push;
}

// How far the light's box reaches beyond the light along `normal`: the
// distance, from the light, of the nearest plane square to `normal` with
// the whole box on the light's side.
fn box_extent(normal: vec3<f32>, light: vec3<f32>, box_min: vec3<f32>, box_max: vec3<f32>) -> f32 {
    return dot(normal, select(box_min, box_max, normal > vec3<f32>(0.0)) - light);
}

// Vertex `vertex`'s far corner for an unlit face with outward normal
// `normal`, lying `depth` beyond the light along it: the vertex pushed
// along its direction away from the light, tilt included, until it meets
// the plane parallel to the face at `extent`, the box's own extent along
// that normal. Every corner lies exactly on that plane, with the whole box
// on the light's side of it, so the face's back cap lies on or outside the
// box: the volume covers everything the light can reach, and stops where
// the box does, as the CPU's clipped hulls do.
//
// A face already past the box keeps its corners where they are. A corner
// whose direction barely approaches the plane, as when the light nearly lies
// in the face's plane, would land more than `FAR_LIMIT` times the vertex's
// distance from the light away, so it goes to infinity instead. That's
// decided per corner, so one back cap can mix finite corners and corners at
// infinity: its triangles are then strips running out to infinity, still
// closed, as every triangle reads the same far vertex for a corner.
fn far_corner(caster: Caster, vertex: u32, light: vec3<f32>, normal: vec3<f32>, depth: f32, extent: f32) -> vec4<f32> {
    let near = vertices[caster.vertices.x + vertex].xyz;
    let direction = away(caster, vertex, light);
    let gap = extent - depth;
    if gap <= 0.0 {
        return vec4<f32>(near, 1.0);
    }
    // How fast moving along the direction closes the gap.
    let rise = dot(normal, direction);
    if rise * FAR_LIMIT * distance(near, light) <= gap {
        return vec4<f32>(direction, 0.0);
    }
    return vec4<f32>(near + (gap / rise) * direction, 1.0);
}

// Reserves `count` indices in draw `draw`, whose region holds `capacity`,
// and returns where they start in `indices`.
fn reserve(draw: u32, count: u32, capacity: u32) -> u32 {
    if count == 0u {
        return 0u;
    }
    let start = atomicAdd(&draws[draw].index_count, count);
    if start + count > capacity {
        atomicSub(&draws[draw].index_count, count);
        return NO_ROOM;
    }
    return draws[draw].first_index + start;
}

fn emit(at: u32, a: u32, b: u32, c: u32) {
    indices[at] = a;
    indices[at + 1u] = b;
    indices[at + 2u] = c;
}

@compute @workgroup_size(WORKGROUP_SIZE)
fn build(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) local: u32) {
    let caster = casters[group.x];
    let light = frame.lights[group.y].position.xyz;
    let box_min = frame.lights[group.y].box_min.xyz;
    let box_max = frame.lights[group.y].box_max.xyz;

    // A brush outside the light's box can't come between the light and
    // anything in it. A still brush's volume for a still light is the CPU's.
    // Both tests read only uniform values, so the whole workgroup returns
    // together, before any barrier.
    if any(caster.bounds_min.xyz > box_max) || any(caster.bounds_max.xyz < box_min) {
        return;
    }
    if caster.vertices.w == 0u && frame.lights[group.y].plane_count.y == 0u {
        return;
    }

    let face_count = caster.topology.y;
    let edge_count = caster.topology.w;

    // 1. Lit faces.
    for (var f = local; f < face_count; f += WORKGROUP_SIZE) {
        let plane = faces[caster.topology.x + f].plane;
        lit[f] = select(0u, 1u, dot(plane.xyz, light) - plane.w > LIT_MARGIN);
    }
    workgroupBarrier();

    // 2. Far corners, and each part's share of the indices. A lit face is
    // the front cap, fanned from its centre into one triangle per corner,
    // as surfaces are. An unlit face's far corners are its back cap, fanned
    // from its first corner. A silhouette edge is a side: two triangles. An
    // edge between two unlit faces is a stitch between their back caps and
    // two spokes, four triangles (step 4).
    let far = frame.sizes.x + group.y * frame.sizes.y;
    for (var f = local; f < face_count; f += WORKGROUP_SIZE) {
        let face = faces[caster.topology.x + f];
        let n = face.corners.y;
        if is_lit(f) {
            face_offset[f] = atomicAdd(&cap_total, 3u * n);
        } else {
            let normal = face.plane.xyz;
            let depth = face.plane.w - dot(normal, light);
            let extent = box_extent(normal, light, box_min, box_max);
            for (var i = 0u; i < n; i += 1u) {
                let corner = face.corners.x + i;
                vertices[far + corner] = far_corner(caster, corners[corner], light, normal, depth, extent);
            }
            face_offset[f] = atomicAdd(&side_total, 3u * (n - 2u));
        }
    }
    for (var e = local; e < edge_count; e += WORKGROUP_SIZE) {
        let edge = edges[caster.topology.z + e];
        let lit_first = is_lit(edge.ends.z);
        let lit_second = is_lit(edge.ends.w);
        if lit_first != lit_second {
            edge_offset[e] = atomicAdd(&side_total, 6u);
        } else if !lit_first {
            edge_offset[e] = atomicAdd(&side_total, 12u);
        }
    }
    workgroupBarrier();
    if local == 0u {
        totals = vec2<u32>(atomicLoad(&cap_total), atomicLoad(&side_total));
    }
    let total = workgroupUniformLoad(&totals);

    // A light inside the brush lights none of its faces, and nothing
    // escapes it to cast.
    if total.x == 0u {
        return;
    }

    // 3. Reserve. The volume needs z-fail if it might reach the eye's
    // near-plane pyramid: if the brush's bounding box isn't wholly outside
    // one of the planes of the light's region. A box rather than a sphere,
    // as a sphere around a slab such as the floor is far larger than the
    // slab. The box grows by the most the side tilt can widen the volume
    // by the time it reaches the eye: the tilt per unit distance, times the
    // furthest any caster vertex is from the near rectangle, at most its
    // distance from the eye plus a metre for the rectangle itself. The
    // sphere about the centroid bounds the vertices' distance from the eye.
    let centre = 0.5 * (caster.bounds_min.xyz + caster.bounds_max.xyz);
    let half = 0.5 * (caster.bounds_max.xyz - caster.bounds_min.xyz);
    let span = distance(frame.eye.xyz, caster.sphere.xyz) + caster.sphere.w + 1.0;
    let grow = MITER_LIMIT * SIDE_TILT * span;
    var z_fail = true;
    for (var i = 0u; i < frame.lights[group.y].plane_count.x; i += 1u) {
        let plane = frame.lights[group.y].planes[i];
        // The box's nearest corner to the plane, against the plane.
        if dot(plane.xyz, centre) - dot(abs(plane.xyz), half) - plane.w > grow {
            z_fail = false;
        }
    }
    let draw = group.y * 4u + select(0u, 2u, z_fail);
    let capacity = frame.lights[group.y].plane_count.zw;
    if local == 0u {
        bases = vec2<u32>(
            reserve(draw, total.x, capacity.x),
            reserve(draw + 1u, total.y, capacity.y),
        );
    }
    workgroupBarrier();
    let base = bases;

    // 4. Indices, all wound counter-clockwise seen from outside the volume.
    let near = caster.vertices.x;
    let centres = caster.vertices.z;
    for (var f = local; f < face_count; f += WORKGROUP_SIZE) {
        let face = faces[caster.topology.x + f];
        let first = face.corners.x;
        let n = face.corners.y;
        if is_lit(f) {
            // The front cap: the lit face as it's drawn.
            if base.x == NO_ROOM {
                continue;
            }
            let at = base.x + face_offset[f];
            for (var i = 0u; i < n; i += 1u) {
                let a = near + corners[first + i];
                let b = near + corners[first + (i + 1u) % n];
                emit(at + 3u * i, centres + f, a, b);
            }
        } else {
            // The back cap: the unlit face pushed out to its far plane.
            // Seen from beyond it, pushing away from the light keeps its
            // winding.
            if base.y == NO_ROOM {
                continue;
            }
            let at = base.y + face_offset[f];
            for (var i = 1u; i + 1u < n; i += 1u) {
                emit(at + 3u * (i - 1u), far + first, far + first + i, far + first + i + 1u);
            }
        }
    }
    for (var e = local; e < edge_count; e += WORKGROUP_SIZE) {
        let edge = edges[caster.topology.z + e];
        let lit_first = is_lit(edge.ends.z);
        let lit_second = is_lit(edge.ends.w);
        if (lit_first && lit_second) || base.y == NO_ROOM {
            continue;
        }
        let at = base.y + edge_offset[e];
        let a = edge.ends.x;
        let b = edge.ends.y;
        // Far corners: of the edge's first vertex in its first face, its
        // second vertex in its first face, then both in its second face.
        let a_first = far + edge.corners.x;
        let b_first = far + edge.corners.y;
        let a_second = far + edge.corners.z;
        let b_second = far + edge.corners.w;
        if lit_first {
            // A side, out to the unlit second face's far corners. The lit
            // face walks the edge from `a` to `b`, so the side walks it
            // back, then out and back.
            emit(at, near + b, near + a, a_second);
            emit(at + 3u, near + b, a_second, b_second);
        } else if lit_second {
            // As above, with the faces' roles swapped: the lit face walks
            // the edge from `b` to `a`.
            emit(at, near + a, near + b, b_first);
            emit(at + 3u, near + a, b_first, a_first);
        } else {
            // Both unlit: a stitch between the two faces' far edges, which
            // lie on the same two rays from the light, then a spoke at each
            // end, from the vertex out along its ray. Each spoke has no
            // area, as its corners all lie on one ray, but closes the mesh
            // between the faces' far corners for that vertex.
            emit(at, b_first, a_first, a_second);
            emit(at + 3u, b_first, a_second, b_second);
            emit(at + 6u, near + a, a_second, a_first);
            emit(at + 9u, near + b, b_first, b_second);
        }
    }
}
