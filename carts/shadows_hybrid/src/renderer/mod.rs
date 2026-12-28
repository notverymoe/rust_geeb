//! The wgpu side of the cart: buffers, render targets, pipelines and
//! passes. The cart drives it one algorithm step at a time through
//! [`Frame`].
//!
//! - [`Renderer`], here: what lives on the GPU between frames, and the
//!   writes that change it: the level's surfaces, the still volumes'
//!   slots, the trash piles and balls, the camera and the lights.
//! - [`frame`]: the passes of one frame, in the order the cart records
//!   them.
//! - [`targets`]: the G-buffer and the lights' accumulation target, and
//!   the bind group layouts the passes read them through.
//! - [`pipelines`]: every render pipeline, with the stencil and depth
//!   state that makes counting work.
//! - [`occlusion`]: each light's box, which shading draws through and
//!   occlusion queries test.
//! - [`piles`]: the trash piles' buffers, their baked fields, and each
//!   light's list of the piles it can be shadowed by.
//! - [`material`]: the carpet every surface wears.
//! - [`timer`]: GPU timestamps around the passes.
//!
//! The shaders are `scene.wgsl`, the G-buffer pass, the volumes and the
//! debug views, and `deferred.wgsl`, the lighting and the trash piles'
//! test; the moving volumes' compute shader is `volumes/extrude/extrude.wgsl`.
//! Notes marked "wgpu:" are choices the API forces rather than choices the
//! algorithm makes.
//!
//! # The GPU, briefly
//!
//! wgpu is a Rust API over the GPU, the same one WebGPU exposes in
//! browsers. Everything here is made of a few kinds of object:
//!
//! - **Buffers** are arrays of bytes on the GPU: vertices, indices, and
//!   records the shaders read, such as the camera or a light. The CPU fills
//!   them through the queue (`queue.write_buffer`); a shader reads them as
//!   a *uniform* (small, the same for every invocation) or as *storage*
//!   (large arrays, and writable).
//! - **Textures** are images: 2D for the render targets, 3D for the trash
//!   piles' fields. A *view* says how one is seen, and a *sampler* how it's
//!   filtered when read between texels.
//! - **Shaders** are programs in WGSL that run on the GPU: a *vertex*
//!   shader places each corner of a triangle on screen, the rasterizer
//!   finds the pixels the triangle covers, and a *fragment* shader runs for
//!   each of them to give its colour. A *compute* shader runs on its own,
//!   with no triangles (`volumes::extrude`).
//! - **Bind groups** hand buffers and textures to a shader, in numbered
//!   slots: `@group(1) @binding(0)` in WGSL is slot 0 of group 1. A *bind
//!   group layout* is the shape of a group, fixed when a pipeline is built;
//!   any group of that shape can be bound to it.
//! - **Pipelines** fix everything about a draw but its data: the shaders,
//!   the vertex format, which faces to cull, and the depth, stencil and
//!   blend state ([`pipelines`]). Switching pipelines is cheap but not
//!   free, so draws are grouped by pipeline.
//! - **Passes** draw into a set of *attachments*, the textures they
//!   render to, each cleared or kept at the start. Drawing is recorded into
//!   a *command encoder*, which GEEB submits to the queue once the frame is
//!   recorded; nothing runs until then. Writes through the queue land
//!   before the encoder submitted after them.
//!
//! # Deferred shading
//!
//! Forward shading draws every surface once per light, sampling its
//! material each time. Deferred shading draws every surface once, into a
//! *G-buffer*: a few textures the size of the screen holding, per pixel,
//! what lighting needs of the surface there, its depth, colour and normal
//! ([`targets`]). Each light is then shaded from the G-buffer, reading
//! those textures instead of drawing geometry. With shadow volumes, each
//! light needs its own pass anyway, for its own stencil count; deferred
//! makes that pass cheap, as it touches no geometry and no material.
//!
//! # Light and colour
//!
//! Lighting adds light, so it works in *linear* values, proportional to
//! the light's energy. Images are stored *sRGB-encoded* for display, which
//! spends more of 8 bits on darks, where eyes are more sensitive; the GPU
//! converts as it reads and writes such textures. *Primaries* fix which
//! red, green and blue the three numbers mean: BT.709 is the usual
//! monitor's, and BT.2020 is wider, holding every colour a display can show
//! with no negative component.
//!
//! The frame is GEEB's virtual framebuffer: linear float light, BT.709
//! primaries, with wide gamut as negative components. The G-buffer pass
//! writes the ambient floor into it. The lights add up in a 4-byte target
//! of their own, in linear BT.2020, added into the frame once every light
//! is in. Its size and format come from the framebuffer's texture, and the
//! targets and pipelines that depend on them are rebuilt by
//! [`reconfigure`](Renderer::reconfigure) when GEEB replaces it.
//!
//! There is no MSAA. A multisampled G-buffer multiplies its memory and
//! bandwidth by the sample count, and lighting it properly means shading
//! per sample, at least on edges. A larger render scale (GEEB's framebuffer
//! sizing) supersamples instead, with nothing here aware of it.

pub(crate) mod frame;
pub(crate) mod material;
mod occlusion;
mod piles;
mod pipelines;
mod targets;
mod timer;

use std::ops::Range;

pub(crate) use frame::Frame;
use material::{Maps, Material};
use occlusion::Occlusion;
pub(crate) use occlusion::eye_near as eye_near_light;
pub(crate) use piles::{MAX_PILES, PILE_CAPACITY};
use piles::{PileShading, Piles};
use pipelines::{Layouts, Pipelines};
use targets::Targets;
use timer::{Step, Timer};

use crate::geometry::hull::ConvexHull;
use crate::geometry::surface::{SurfaceMesh, Vertex};
use crate::lights::PointLight;
use crate::piles::Pile;
use crate::settings;
use crate::volumes::build::StillVolume;
use crate::volumes::extrude::Volumes;
use crate::volumes::still::ShadowVolume;
use geeb::wgpu::{self, util::DeviceExt};
use glam::{DVec3, Mat4};

/// Bytes per still shadow-volume vertex: a position.
const VOLUME_VERTEX_SIZE: u64 = size_of::<[f32; 3]>() as u64;

/// Bytes of `Light` in `deferred.wgsl`: five `vec4`s.
const LIGHT_SIZE: u64 = 80;

/// A still volume's triangles, as the volume buffer holds them.
pub(crate) struct VolumeVertices {
    bytes: Vec<u8>,
    /// How many vertices are the front cap's, which come first so that the
    /// cap can be drawn with its own bias.
    caps: u32,
}

impl VolumeVertices {
    pub(crate) fn new(volume: &ShadowVolume) -> Self {
        let ShadowVolume { hull, cap_faces } = volume;
        let mut bytes = Vec::with_capacity(hull.triangles().count() * 3 * VOLUME_VERTEX_SIZE as usize);
        for position in hull.triangles().flatten() {
            for value in position.as_vec3().to_array() {
                bytes.extend(value.to_ne_bytes());
            }
        }
        Self { bytes, caps: hull.face_triangles(0..*cap_faces).count() as u32 * 3 }
    }
}

/// Creates the still volumes' buffer, with room for this many vertices.
fn still_buffer(device: &wgpu::Device, vertices: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("still shadow volumes"),
        // wgpu: a zero-sized buffer can't be bound, so it holds at least
        // one vertex.
        size: u64::from(vertices.max(1)) * VOLUME_VERTEX_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Where one still shadow volume lives in the volume buffer, in vertices.
#[derive(Clone, Default)]
struct Slot {
    /// The volume's first vertex.
    start: u32,
    /// How many it has; 0 for no volume.
    len: u32,
    /// How many of those, from the start, are the front cap's.
    caps: u32,
}

impl Slot {
    /// The vertices to draw.
    const fn range(&self) -> Range<u32> {
        self.start..self.start + self.len
    }

    /// The front cap's vertices.
    const fn caps(&self) -> Range<u32> {
        self.start..self.start + self.caps
    }

    /// The vertices of every other face.
    const fn sides(&self) -> Range<u32> {
        self.start + self.caps..self.start + self.len
    }
}

/// Packs floats into bytes, in the order the GPU reads them.
fn float_bytes(floats: impl IntoIterator<Item = f32>) -> Vec<u8> {
    floats.into_iter().flat_map(f32::to_ne_bytes).collect()
}

/// A light as `Light` in `deferred.wgsl` reads it, with `piles`, the start
/// and length of its pile list. wgpu: uniform buffers follow WGSL's layout
/// rules, where a `vec3` takes 16 bytes, so every field is padded to four
/// floats. The box's minimum carries the falloff radius in its padding.
fn light_uniform(light: &PointLight, piles: [u32; 2]) -> Vec<u8> {
    let fields = [
        light.position.as_vec3().extend(1.0),
        light.colour.extend(1.0),
        light.box_min.as_vec3().extend(light.falloff_radius() as f32),
        light.box_max.as_vec3().extend(0.0),
    ];
    let mut bytes = float_bytes(fields.iter().flat_map(glam::Vec4::to_array));
    bytes.extend([piles[0], piles[1], 0, 0].into_iter().flat_map(u32::to_ne_bytes));
    bytes
}

/// Everything the GPU keeps between frames.
pub(crate) struct Renderer {
    /// Every brush face as triangle soup, drawn by the G-buffer pass: the
    /// level's, then each mover's, rewritten as it moves.
    surfaces: wgpu::Buffer,
    surface_count: u32,
    /// Per mover: its range of `surfaces`, in vertices. A mover is a box
    /// moved without turning, so its range never changes size.
    movers: Vec<Range<u32>>,
    /// The still volumes, as triangle soup of positions, one after another.
    /// It's empty until they're all built.
    still: wgpu::Buffer,
    /// Per light, per brush: its still volume's place in `still`, empty for
    /// every pair that moves.
    slots: Vec<Vec<Slot>>,
    /// The moving volumes, extruded by a compute shader each frame, and the
    /// indirect draws that hold them.
    moving: Volumes,
    /// The camera's transform and its inverse, rewritten each frame.
    camera: wgpu::Buffer,
    camera_layout: wgpu::BindGroupLayout,
    camera_group: wgpu::BindGroup,
    /// Each light's `Light` record, rewritten each frame.
    light_buffers: Vec<wgpu::Buffer>,
    light_groups: Vec<wgpu::BindGroup>,
    light_layout: wgpu::BindGroupLayout,
    gbuffer_layout: wgpu::BindGroupLayout,
    /// The accumulation target as the pass adding it into the frame reads
    /// it.
    accumulation_layout: wgpu::BindGroupLayout,
    material: Material,
    pipelines: Pipelines,
    targets: Targets,
    /// GPU time per pass.
    timer: Timer,
    /// Each light's box, for shading through and for occlusion culling.
    occlusion: Occlusion,
    /// The trash piles: their spheres, headers and baked fields for the
    /// shadow test, and their meshes.
    piles: Piles,
    /// What the shading reads of the piles besides their buffers: the
    /// baked fields and the half-resolution mask.
    pile_layout: wgpu::BindGroupLayout,
    pile_shading: PileShading,
    /// The trash balls out of their piles, held or falling: one unit
    /// sphere's mesh and its vertex count, and per ball, an instance of it,
    /// its centre and radius, rewritten every frame, and how many there are.
    ball_mesh: wgpu::Buffer,
    ball_vertices: u32,
    ball_instances: wgpu::Buffer,
    ball_count: u32,
}

impl Renderer {
    /// Uploads the level and builds everything for rendering into
    /// `framebuffer`. `movers` holds each mover's surfaces where it starts,
    /// and `brushes` every brush, the movers' included, for the moving
    /// volumes, with `brush_moves` saying which are movers and `light_moves`
    /// which lights move: together they fix how much room the moving
    /// volumes get. The still volumes come once they're built, through
    /// [`set_still_volumes`](Self::set_still_volumes).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &SurfaceMesh,
        movers: &[SurfaceMesh],
        brushes: &[ConvexHull],
        brush_moves: &[bool],
        light_moves: &[bool],
        framebuffer: &wgpu::Texture,
    ) -> Self {
        // The level's surfaces, then each mover's after them.
        let mut triangles = mesh.triangles.clone();
        let mut mover_ranges = Vec::new();
        for mover in movers {
            let start = triangles.len() as u32;
            triangles.extend_from_slice(&mover.triangles);
            mover_ranges.push(start..triangles.len() as u32);
        }
        let surfaces = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("surfaces"),
            contents: &float_bytes(triangles.iter().flat_map(Vertex::floats)),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });

        let light_count = light_moves.len();
        let slots = vec![vec![Slot::default(); brushes.len()]; light_count];
        let still = still_buffer(device, 0);
        let moving = Volumes::new(device, brushes, brush_moves, light_moves);

        // Group 0 holds the camera in every pass. The G-buffer pass binds the
        // material at group 1; a light's shading pass binds the light at
        // group 1, with the trash piles it tests, the G-buffer at group 2 and
        // the piles' fields at group 3; the pass adding the accumulation into
        // the frame binds it alone, at group 3, so it can share
        // `deferred.wgsl` with the shading.
        let camera_layout = targets::uniform_layout(device, "camera layout", wgpu::ShaderStages::VERTEX_FRAGMENT);
        let light_layout = targets::light_layout(device);
        let piles = Piles::new(device, light_count);
        let gbuffer_layout = targets::gbuffer_layout(device);
        let accumulation_layout = targets::accumulation_layout(device);
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: size_of::<[f32; 32]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = targets::uniform_group(device, &camera_layout, &camera);
        let light_buffers: Vec<wgpu::Buffer> = (0..light_count)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("light"),
                    size: LIGHT_SIZE,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let light_groups = light_buffers
            .iter()
            .map(|buffer| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("light"),
                    layout: &light_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: piles.spheres.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: piles.headers.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: piles.lists.as_entire_binding() },
                    ],
                })
            })
            .collect();

        let targets = Targets::new(device, framebuffer, &gbuffer_layout, &accumulation_layout);
        let material = Material::new(device, queue);
        let pile_layout = PileShading::layout(device);
        let pile_shading = PileShading::new(device, &pile_layout, &piles, framebuffer.size());
        let pipelines = Pipelines::new(
            device,
            &Layouts {
                camera: &camera_layout,
                light: &light_layout,
                gbuffer: &gbuffer_layout,
                material: &material.layout,
                accumulation: &accumulation_layout,
                pile: &pile_layout,
            },
            targets.frame_format,
        );
        let occlusion = Occlusion::new(device, &camera_layout, light_count);
        let ball_mesh = crate::piles::ball::unit_mesh();

        Self {
            surfaces,
            surface_count: triangles.len() as u32,
            movers: mover_ranges,
            still,
            slots,
            moving,
            camera,
            camera_layout,
            camera_group,
            light_buffers,
            light_groups,
            light_layout,
            gbuffer_layout,
            accumulation_layout,
            material,
            pipelines,
            targets,
            timer: Timer::new(device, queue, light_moves.to_vec()),
            occlusion,
            piles,
            pile_layout,
            pile_shading,
            ball_mesh: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("trash ball"),
                contents: &float_bytes(ball_mesh.iter().flat_map(Vertex::floats)),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            ball_vertices: ball_mesh.len() as u32,
            ball_instances: ball_buffer(device, 0),
            ball_count: 0,
        }
    }

    /// Makes the still volumes' buffer, which fits them exactly as they never
    /// change, and writes them all at once.
    pub(crate) fn set_still_volumes(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, volumes: &[StillVolume]) {
        let mut bytes = Vec::with_capacity(volumes.iter().map(|volume| volume.vertices.bytes.len()).sum());
        let mut start = 0;
        for StillVolume { light, brush, vertices, .. } in volumes {
            let len = (vertices.bytes.len() as u64 / VOLUME_VERTEX_SIZE) as u32;
            self.slots[*light][*brush] = Slot { start, len, caps: vertices.caps };
            start += len;
            bytes.extend_from_slice(&vertices.bytes);
        }
        self.still = still_buffer(device, start);
        queue.write_buffer(&self.still, 0, &bytes);
    }

    /// Rewrites mover `index`'s surfaces from `mesh`, built where it is now.
    /// One queue write, of this mover only.
    pub(crate) fn write_mover(&self, queue: &wgpu::Queue, index: usize, mesh: &SurfaceMesh) {
        let range = &self.movers[index];
        if mesh.triangles.len() != range.len() {
            log::warn!("shadows: mover {index} changed shape; it's no longer drawn where it is");
            return;
        }
        let vertex_size = (Vertex::FLOATS * size_of::<f32>()) as u64;
        queue.write_buffer(
            &self.surfaces,
            u64::from(range.start) * vertex_size,
            &float_bytes(mesh.triangles.iter().flat_map(Vertex::floats)),
        );
    }

    /// Rewrites brush `index`, a mover, for the moving volumes, as `brush`,
    /// where it is now.
    pub(crate) fn write_brush(&self, queue: &wgpu::Queue, index: usize, brush: &ConvexHull) {
        self.moving.write_brush(queue, index, brush);
    }

    /// Writes trash pile `index`, as `pile` now is, with its render `mesh`;
    /// its field is baked at the start of the next frame. Piles are written
    /// in order the first time.
    pub(crate) fn write_pile(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        index: usize,
        pile: &Pile,
        mesh: &[Vertex],
    ) {
        self.piles.write(device, queue, index, pile, mesh);
    }

    /// Writes the trash balls out of their piles, as their centres and
    /// radii, growing the instance buffer if they outgrew it.
    pub(crate) fn write_balls(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, balls: &[(DVec3, f64)]) {
        let bytes = float_bytes(balls.iter().flat_map(|&(centre, radius)| centre.extend(radius).as_vec4().to_array()));
        if bytes.len() as u64 > self.ball_instances.size() {
            self.ball_instances = ball_buffer(device, bytes.len() as u64 * 2);
        }
        if !bytes.is_empty() {
            queue.write_buffer(&self.ball_instances, 0, &bytes);
        }
        self.ball_count = balls.len() as u32;
    }

    /// Whether light `light`'s box was hidden when last queried.
    pub(crate) fn light_hidden(&self, light: usize) -> bool {
        self.occlusion.hidden(light)
    }

    /// Notes a frame drawing `shown` lights and skipping `skipped`, for the
    /// occlusion report.
    pub(crate) const fn note_lights(&mut self, shown: usize, skipped: usize) {
        self.occlusion.note(shown, skipped);
    }

    /// Takes whatever the GPU has handed back since the last call: pass
    /// timings and occlusion results. Call each tick, after polling the
    /// device.
    pub(crate) fn poll(&mut self) {
        self.timer.poll();
        self.occlusion.poll();
    }

    /// Forgets which lights were hidden, for when the camera jumps.
    pub(crate) fn forget_hidden_lights(&mut self) {
        self.occlusion.forget();
    }

    /// Starts what [`report`](Self::report) logs afresh.
    pub(crate) fn restart_report(&mut self) {
        self.timer.restart();
        self.occlusion.restart();
    }

    /// Logs the GPU timings and the lights occlusion culling skipped since
    /// the last report, labelled `label`.
    pub(crate) fn report(&mut self, label: &str) {
        self.timer.report(label);
        self.occlusion.report(label);
    }

    /// Gives every surface the material's `maps`, once they're loaded.
    pub(crate) fn set_maps(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, maps: &Maps) {
        self.material.set_maps(device, queue, maps);
    }

    /// Rebuilds everything that depends on the framebuffer, after GEEB
    /// replaced it: the targets matching its size, and the pipelines
    /// matching its format.
    pub(crate) fn reconfigure(&mut self, device: &wgpu::Device, framebuffer: &wgpu::Texture) {
        self.targets = Targets::new(device, framebuffer, &self.gbuffer_layout, &self.accumulation_layout);
        self.pipelines = Pipelines::new(
            device,
            &Layouts {
                camera: &self.camera_layout,
                light: &self.light_layout,
                gbuffer: &self.gbuffer_layout,
                material: &self.material.layout,
                accumulation: &self.accumulation_layout,
                pile: &self.pile_layout,
            },
            self.targets.frame_format,
        );
        self.pile_shading = PileShading::new(device, &self.pile_layout, &self.piles, framebuffer.size());
    }

    /// Begins a frame seen through `view_proj`, lit by `lights` as they are
    /// now, recorded into `encoder` and drawn into `framebuffer`.
    pub(crate) fn begin_frame<'a>(
        &'a self,
        queue: &'a wgpu::Queue,
        encoder: &'a mut wgpu::CommandEncoder,
        framebuffer: &'a wgpu::TextureView,
        view_proj: Mat4,
        lights: &[PointLight],
    ) -> Frame<'a> {
        self.timer.begin();
        self.occlusion.begin(queue, lights);
        self.piles.begin(queue, lights);
        // Piles changed since the last frame: their fields baked before any
        // pass reads them. The bake reads spheres and headers through a light
        // group, as the shading does.
        if let Some(light_group) = self.light_groups.first() {
            let timestamps = || self.timer.pass(Step::PileBake, None);
            let every_frame = settings::get().pile_rebake;
            self.piles.bake(encoder, &self.pipelines.bake_pile, light_group, every_frame, timestamps);
        }
        // wgpu: queue writes land before the encoder that follows them is
        // submitted, so every pass of this frame sees them.
        let camera = view_proj.to_cols_array().into_iter().chain(view_proj.inverse().to_cols_array());
        queue.write_buffer(&self.camera, 0, &float_bytes(camera));
        for (index, (buffer, light)) in self.light_buffers.iter().zip(lights).enumerate() {
            queue.write_buffer(buffer, 0, &light_uniform(light, self.piles.range(index)));
        }
        Frame::new(self, queue, encoder, framebuffer)
    }
}

/// A vertex buffer for the balls out of their piles, of `size` bytes.
fn ball_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("trash balls"),
        // wgpu: a zero-sized buffer can't be bound.
        size: size.max(4),
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
