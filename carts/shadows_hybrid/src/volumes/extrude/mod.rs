//! Moving shadow volumes, extruded on the GPU every frame: the buffers
//! `extrude.wgsl` reads and writes, its pipeline, and the indirect draws it
//! leaves for the light passes.
//!
//! Every frame, one dispatch builds the volumes of everything that moves:
//! every mover's for every light, and every brush's for each moving light,
//! one workgroup each. A still brush's volume for a still light is the
//! CPU's, built once ([`still`](super::still)); its workgroup stops at once.
//! Nothing is kept between frames, so moving costs the CPU nothing but a
//! write of the light or the brush, and the choice of z-pass or z-fail,
//! which depends on the camera, is made where the volume is built.
//!
//! # Compute shaders, briefly
//!
//! A compute shader runs a function many times in parallel, with no
//! triangles involved. One *dispatch* runs a grid of *workgroups*; each
//! workgroup is a batch of *invocations* (here 64) that run together on one
//! part of the GPU and share a little fast *workgroup memory*. Invocations
//! of different workgroups can't see each other's work. A *barrier* makes
//! every invocation of a workgroup wait until all have reached it, so what
//! one wrote to workgroup memory before it, the rest read after.
//!
//! Where every workgroup writes into one shared buffer, they claim their
//! room with an *atomic add*: one invocation adds its count to a shared
//! total and gets back the total before it, which is where its writes
//! start. No two workgroups get the same room, whatever order they run in.
//!
//! An *indirect draw* takes its vertex count from a buffer on the GPU
//! rather than from the CPU. The shader counts its triangles into the draw
//! arguments as it reserves room, and the light passes draw whatever was
//! built, so the CPU never waits to learn how much that was.
//!
//! # Points at infinity
//!
//! GPU positions are *homogeneous*: four numbers `(x, y, z, w)`, meaning
//! the point `(x/w, y/w, z/w)`. With `w` = 1 that's an ordinary point. With
//! `w` = 0 it's a direction: the point infinitely far along `(x, y, z)`.
//! The camera's projection handles such points as well as any, landing
//! them at depth 0 with its infinite far plane, so a volume can reach out
//! to infinity and still be a closed solid, drawn as finite triangles.
//!
//! # The extrusion
//!
//! One workgroup builds one brush's volume for one light, in four steps
//! with a barrier between each, so every invocation reads the same lit
//! flags and the volume is closed by how it's indexed:
//!
//! 1. **Lit faces:** a face is lit if the light is in front of its plane by
//!    more than `LIT_MARGIN`, a few f32 steps, so a light lying in a face's
//!    plane leaves it unlit however the dot product rounds.
//! 2. **Far corners and claims:** each unlit face's corners are pushed away
//!    from the light, each along its vertex's direction, onto the plane
//!    parallel to the face at the light box's extent along its normal,
//!    which has the whole box on the light's side; a face already past the
//!    box keeps its corners. A corner whose direction barely approaches
//!    that plane, so it would land more than 256 times its distance from
//!    the light away, goes to infinity (`w` = 0) instead. That's decided
//!    per corner, so a back cap can mix the two; it stays closed, as every
//!    triangle reads the same far vertex for a corner. Every part then
//!    claims its indices: a lit face is a front cap, fanned from its centre
//!    as surfaces are; an unlit face's far corners are its back cap; a
//!    silhouette edge, between a lit and an unlit face, is a side; an edge
//!    between two unlit faces is a stitch between their back caps, which
//!    have separate far corners, plus two degenerate spokes along its ends'
//!    rays.
//! 3. **Reserve:** the volume goes to z-fail if its brush's bounds, grown
//!    by the most the side tilt can widen it, aren't wholly outside one
//!    plane of the region where a volume could break z-pass
//!    ([`z_fail_region`]). One invocation reserves the workgroup's indices
//!    in the light's draw with an atomic add.
//! 4. **Indices,** wound counter-clockwise from outside.
//!
//! Each silhouette vertex's direction is turned out by the miter of its two
//! silhouette edges' side normals, `SIDE_TILT` per unit distance, at most
//! `MITER_LIMIT` times that, so neighbouring volumes overlap instead of
//! meeting on a shared plane, as the CPU's turned side planes do.
//!
//! The dispatch covers every brush for every light; a workgroup returns at
//! once, before any barrier, if its brush lies outside the light's box or
//! if both stand still.
//!
//! # The buffers
//!
//! - **Brushes,** written at load and again for a mover as it moves:
//!   `casters` (one record each), `faces` (each face's drawn plane and its
//!   corners' range), `corners` and `edges`. Movers only translate, so only
//!   positions and planes are rewritten, never topology.
//! - **Volume vertices:** each brush's own vertices and face centres, as
//!   points (`w = 1`), written by the CPU; then, per light, one far vertex
//!   per face corner, written by the shader: the corner pushed away from
//!   the light onto its face's back-cap plane, where the light's box ends
//!   along the face's normal, or a direction (`w = 0`) where that plane
//!   would be too far away.
//! - **Indices:** per light, four regions, one per draw: caps counted with
//!   z-pass, the rest with z-pass, caps with z-fail, the rest with z-fail.
//!   Each region holds the most its light could need: for a moving light,
//!   the sum over every brush of its most indices; for a still one, over
//!   the movers only, as its other volumes are the CPU's. No reservation
//!   can overflow it, and still lights in a scene with no movers take no
//!   room at all. Which lights move is fixed when the buffers are built.
//! - **Draws:** wgpu's indexed indirect arguments, four per light, reset
//!   each frame to empty, then counted up by the shader's reservations.

use super::still::{MITER_LIMIT, SIDE_TILT, z_fail_region};
use super::{Counting, Part};
use crate::geometry::hull::ConvexHull;
use crate::lights::PointLight;
use geeb::wgpu::{self, util::DeviceExt};
use glam::{DVec3, Vec4};

/// The most lights the frame uniform holds. Must match `extrude.wgsl`, as
/// must the constants below.
pub(crate) const MAX_LIGHTS: usize = 64;

/// The most planes a light's z-fail region keeps. Its hull has at most
/// eight faces; any past this would be dropped, leaving the region larger
/// and more volumes on z-fail, which is only slower.
const MAX_PLANES: usize = 16;

/// The most faces and edges a brush may have: the shader keeps a flag per
/// face and an offset per face and edge in workgroup memory. A convex
/// brush with 64 faces has at most 186 edges.
const MAX_FACES: usize = 64;
const MAX_EDGES: usize = 192;

/// Bytes of one `Caster` and one `Face` in `extrude.wgsl`.
const CASTER_SIZE: u64 = 80;
const FACE_SIZE: u64 = 32;

/// Bytes of one volume vertex: a homogeneous position.
pub(crate) const VERTEX_SIZE: u64 = 16;

/// Bytes of one `Light` in `extrude.wgsl`: four vectors and the planes.
const LIGHT_SIZE: usize = 16 * (4 + MAX_PLANES);

/// Bytes of wgpu's indexed indirect draw arguments: five 32-bit values.
const DRAW_SIZE: u64 = 20;

/// The draw for `light`'s volumes of one counting and one part: its index
/// among the draws, in the order `extrude.wgsl` reserves them.
const fn draw_index(light: usize, counting: Counting, part: Part) -> usize {
    let counting = match counting {
        Counting::ZPass => 0,
        Counting::ZFail => 2,
    };
    let part = match part {
        Part::Caps => 0,
        Part::Sides => 1,
    };
    light * 4 + counting + part
}

/// Where one brush lives in the buffers.
struct Placement {
    /// Its first vertex in the volume vertex buffer. Its face centres
    /// follow its vertices.
    near: u32,
    /// Its first face in `faces`.
    face: u32,
    /// Its first corner in `corners`.
    corner: u32,
    /// Its first edge in `edges`.
    edge: u32,
}

/// Packs values into bytes, in the order the GPU reads them.
fn bytes<T: Copy, const N: usize>(values: impl IntoIterator<Item = T>, to_bytes: fn(T) -> [u8; N]) -> Vec<u8> {
    values.into_iter().flat_map(to_bytes).collect()
}

fn floats(values: impl IntoIterator<Item = f32>) -> Vec<u8> {
    bytes(values, f32::to_ne_bytes)
}

fn uints(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    bytes(values, u32::to_ne_bytes)
}

/// The brush's `Caster` record. `moves` says whether it's a mover.
fn caster_bytes(brush: &ConvexHull, placement: &Placement, moves: bool) -> Vec<u8> {
    let centre = brush.centroid();
    let radius = brush.vertices.iter().map(|v| v.distance(centre)).fold(0.0, f64::max);
    let (min, max) = brush.bounds();
    let mut out =
        floats([centre.extend(radius), min.extend(0.0), max.extend(0.0)].iter().flat_map(|v| v.as_vec4().to_array()));
    let vertex_count = brush.vertices.len() as u32;
    out.extend(uints([placement.face, brush.faces.len() as u32, placement.edge, brush.edges.len() as u32]));
    out.extend(uints([placement.near, vertex_count, placement.near + vertex_count, u32::from(moves)]));
    out
}

/// The brush's `Face` records: each face's plane through its welded
/// corners, as it's drawn, and its corners' range.
fn face_bytes(brush: &ConvexHull, placement: &Placement) -> Vec<u8> {
    let mut out = Vec::new();
    let mut corner = placement.corner;
    for (i, face) in brush.faces.iter().enumerate() {
        let plane = brush.welded_plane(i);
        out.extend(floats(plane.normal.as_vec3().extend(plane.dist as f32).to_array()));
        let count = face.winding.len() as u32;
        out.extend(uints([corner, count, 0, 0]));
        corner += count;
    }
    out
}

/// The brush's `Edge` records: each edge's vertices and faces within the
/// brush, then the corner, in the whole `corners` buffer, of each of its
/// vertices in each of its faces: the first vertex's in the first face, the
/// second's in the first face, the first's in the second face, then the
/// second's in the second face. Far vertices are kept per corner, so the
/// shader finds a face's far point for either end of an edge with these.
fn edge_bytes(brush: &ConvexHull, placement: &Placement) -> Vec<u8> {
    let mut first = Vec::with_capacity(brush.faces.len());
    let mut corner = placement.corner;
    for face in &brush.faces {
        first.push(corner);
        corner += face.winding.len() as u32;
    }
    let corner_of = |face: u32, vertex: u32| {
        let winding = &brush.faces[face as usize].winding;
        let at = winding.iter().position(|&v| v == vertex).expect("an edge's vertex is on its faces");
        first[face as usize] + at as u32
    };
    uints(brush.edges.iter().flat_map(|e| {
        let ([a, b], [f, g]) = (e.vertices, e.faces);
        [a, b, f, g, corner_of(f, a), corner_of(f, b), corner_of(g, a), corner_of(g, b)]
    }))
}

/// The brush's own volume vertices: its vertices, then its face centres,
/// as points. Each is rounded to f32 as the surfaces round it, so the
/// front cap's triangles are the surfaces' own.
fn near_bytes(brush: &ConvexHull) -> Vec<u8> {
    let centres = (0..brush.faces.len()).map(|i| brush.face_centre(i));
    floats(brush.vertices.iter().copied().chain(centres).flat_map(|v| v.as_vec3().extend(1.0).to_array()))
}

/// The most indices the brush's volume can take: its front cap fans one
/// triangle per corner of every face, its back cap at most `corners - 2`
/// per face, and every edge at most four triangles: a stitch and two
/// spokes between two unlit faces, or two for a side. Returned as
/// `(caps, rest)`.
fn max_indices(brush: &ConvexHull) -> (u32, u32) {
    let corners = |face: &crate::geometry::hull::Face| face.winding.len() as u32;
    let caps = brush.faces.iter().map(|f| 3 * corners(f)).sum();
    let back = brush.faces.iter().map(|f| 3 * (corners(f) - 2)).sum::<u32>();
    (caps, back + 12 * brush.edges.len() as u32)
}

/// The GPU objects that build and hold every light's shadow volumes.
pub(crate) struct Volumes {
    casters: wgpu::Buffer,
    faces: wgpu::Buffer,
    /// Volume vertices: see the module docs.
    pub(crate) vertices: wgpu::Buffer,
    pub(crate) indices: wgpu::Buffer,
    pub(crate) draws: wgpu::Buffer,
    frame: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    placements: Vec<Placement>,
    /// Per brush, whether it's a mover.
    moves: Vec<bool>,
    /// Per light, whether it moves.
    light_moves: Vec<bool>,
    /// Per light, its index capacity for caps and for the rest, in each
    /// counting's regions.
    capacities: Vec<[u32; 2]>,
    /// As `Frame.sizes` in `extrude.wgsl`: where far vertices start, and how
    /// many each light has.
    layout: [u32; 2],
    /// The draws as each frame starts: every one empty, at its own region.
    empty_draws: Vec<u8>,
}

impl Volumes {
    /// Uploads `brushes`, where `moves` says which are movers, and builds
    /// everything for one light per entry of `light_moves`, which says
    /// which lights move.
    ///
    /// # Panics
    ///
    /// With more lights than `MAX_LIGHTS`, or a brush with more faces or
    /// edges than the shader's workgroup memory holds. Both are the level's
    /// to fix.
    pub(crate) fn new(device: &wgpu::Device, brushes: &[ConvexHull], moves: &[bool], light_moves: &[bool]) -> Self {
        let light_count = light_moves.len();
        assert!(light_count <= MAX_LIGHTS, "{light_count} lights, over {MAX_LIGHTS}");
        assert_eq!(brushes.len(), moves.len());

        let mut placements = Vec::new();
        let (mut near, mut face, mut corner, mut edge) = (0, 0, 0, 0);
        // The most indices, caps and the rest, of every brush's volume, and
        // of the movers' alone.
        let (mut every, mut movers) = ([0, 0], [0, 0]);
        for (brush, &moves) in brushes.iter().zip(moves) {
            assert!(brush.faces.len() <= MAX_FACES && brush.edges.len() <= MAX_EDGES, "a brush is too complex");
            placements.push(Placement { near, face, corner, edge });
            near += (brush.vertices.len() + brush.faces.len()) as u32;
            face += brush.faces.len() as u32;
            corner += brush.faces.iter().map(|f| f.winding.len() as u32).sum::<u32>();
            edge += brush.edges.len() as u32;
            let (caps, sides) = max_indices(brush);
            every = [every[0] + caps, every[1] + sides];
            if moves {
                movers = [movers[0] + caps, movers[1] + sides];
            }
        }
        // One far vertex per corner, per light.
        let far = corner;
        let layout = [near, far];
        let capacities: Vec<[u32; 2]> =
            light_moves.iter().map(|&light_moves| if light_moves { every } else { movers }).collect();

        let mut caster_data = Vec::new();
        let mut face_data = Vec::new();
        let mut corner_data = Vec::new();
        let mut edge_data = Vec::new();
        let mut vertex_data = Vec::new();
        for ((brush, placement), &moves) in brushes.iter().zip(&placements).zip(moves) {
            caster_data.extend(caster_bytes(brush, placement, moves));
            face_data.extend(face_bytes(brush, placement));
            corner_data.extend(uints(brush.faces.iter().flat_map(|f| f.winding.iter().copied())));
            edge_data.extend(edge_bytes(brush, placement));
            vertex_data.extend(near_bytes(brush));
        }
        // The far vertices start empty: the shader writes them.
        vertex_data.resize(vertex_data.len() + light_count * far as usize * VERTEX_SIZE as usize, 0);

        // wgpu: a zero-sized buffer can't be bound, so each holds at least
        // something.
        let at_least = |mut data: Vec<u8>| {
            if data.is_empty() {
                data.resize(16, 0);
            }
            data
        };
        let storage = |label, data: Vec<u8>, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &at_least(data),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | usage,
            })
        };
        let casters = storage("casters", caster_data, wgpu::BufferUsages::empty());
        let faces = storage("caster faces", face_data, wgpu::BufferUsages::empty());
        let corners = storage("caster corners", corner_data, wgpu::BufferUsages::empty());
        let edges = storage("caster edges", edge_data, wgpu::BufferUsages::empty());
        // COPY_SRC, so a test can read back what the shader built.
        let vertices =
            storage("volume vertices", vertex_data, wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC);

        // Each light's region follows the last, and each draw's lies within
        // its light's: caps with z-pass, the rest with z-pass, caps with
        // z-fail, the rest with z-fail.
        let mut region = 0;
        let mut empty_draws = Vec::new();
        for &[caps, sides] in &capacities {
            for start in [region, region + caps, region + caps + sides, region + 2 * caps + sides] {
                empty_draws.extend(uints([0, 1, start, 0, 0]));
            }
            region += 2 * (caps + sides);
        }
        let indices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("volume indices"),
            size: (u64::from(region) * 4).max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let draws =
            storage("volume draws", empty_draws.clone(), wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_SRC);

        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("volume frame"),
            size: (32 + MAX_LIGHTS * LIGHT_SIZE) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("extrude.wgsl"));
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("shadow volumes"),
            // wgpu derives the bind group layout from the shader.
            layout: None,
            module: &shader,
            entry_point: Some("build"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("SIDE_TILT", SIDE_TILT), ("MITER_LIMIT", MITER_LIMIT)],
                ..Default::default()
            },
            cache: None,
        });
        let buffers = [&casters, &faces, &corners, &edges, &frame, &vertices, &indices, &draws];
        let entries: Vec<wgpu::BindGroupEntry> = buffers
            .iter()
            .enumerate()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow volumes"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });

        Self {
            casters,
            faces,
            vertices,
            indices,
            draws,
            frame,
            pipeline,
            group,
            placements,
            moves: moves.to_vec(),
            light_moves: light_moves.to_vec(),
            capacities,
            layout,
            empty_draws,
        }
    }

    /// Rewrites brush `index` as `brush`, which must have the same topology
    /// as before: a mover, translated. Three queue writes, of this brush
    /// only.
    pub(crate) fn write_brush(&self, queue: &wgpu::Queue, index: usize, brush: &ConvexHull) {
        let placement = &self.placements[index];
        let bytes = caster_bytes(brush, placement, self.moves[index]);
        queue.write_buffer(&self.casters, index as u64 * CASTER_SIZE, &bytes);
        queue.write_buffer(&self.faces, u64::from(placement.face) * FACE_SIZE, &face_bytes(brush, placement));
        queue.write_buffer(&self.vertices, u64::from(placement.near) * VERTEX_SIZE, &near_bytes(brush));
    }

    /// Records the dispatch that builds the volumes of whatever moves, with
    /// `lights` as they are now, seen by an eye at `eye` whose near-plane
    /// rectangle has corners `near`. The draws it fills are read by
    /// [`draw_offset`](Self::draw_offset).
    pub(crate) fn build(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        lights: &[PointLight],
        eye: DVec3,
        near: [DVec3; 4],
    ) {
        debug_assert_eq!(lights.len(), self.light_moves.len());
        let mut data = floats(eye.as_vec3().extend(0.0).to_array());
        data.extend(uints([self.layout[0], self.layout[1], 0, 0]));
        for ((light, &moves), &[caps, sides]) in lights.iter().zip(&self.light_moves).zip(&self.capacities) {
            let planes = z_fail_region(light.position, eye, near);
            let vectors = [light.position, light.box_min, light.box_max].map(|v| v.as_vec3().extend(0.0));
            data.extend(floats(vectors.iter().flat_map(Vec4::to_array)));
            let kept = planes.len().min(MAX_PLANES);
            data.extend(uints([kept as u32, u32::from(moves), caps, sides]));
            let mut plane_data = floats(
                planes[..kept].iter().flat_map(|plane| plane.normal.as_vec3().extend(plane.dist as f32).to_array()),
            );
            plane_data.resize(16 * MAX_PLANES, 0);
            data.extend(plane_data);
        }
        // wgpu: queue writes land before the encoder that follows them is
        // submitted, so the dispatch sees this frame's lights and empty
        // draws.
        queue.write_buffer(&self.frame, 0, &data);
        queue.write_buffer(&self.draws, 0, &self.empty_draws);

        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("shadow volumes"), timestamp_writes: None });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(self.placements.len() as u32, self.light_moves.len() as u32, 1);
    }

    /// Where in `draws` the indirect draw of `light`'s volumes for one
    /// counting and one part is.
    pub(crate) const fn draw_offset(light: usize, counting: Counting, part: Part) -> u64 {
        draw_index(light, counting, part) as u64 * DRAW_SIZE
    }
}

#[cfg(test)]
mod tests;
