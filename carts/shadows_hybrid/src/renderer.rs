//! The wgpu side of the cart: buffers, render targets, pipelines and
//! passes. `main.rs` drives it one algorithm step at a time through
//! `Frame`.
//!
//! Shadow volumes come two ways, and a light's of both kinds count into
//! the same stencil:
//!
//! - **Still:** a still brush's volume for a still light, a convex hull
//!   clipped to the light's box, built on the CPU once (`shadow.rs`) and
//!   written here into a slot of its own in one buffer. Each frame the CPU
//!   picks z-pass or z-fail for it, and it's drawn from its slot.
//! - **Moving:** every mover's volume for every light, and every brush's for
//!   a moving light, extruded by a compute shader each frame (`volumes.rs`)
//!   and drawn by the indirect draws it fills, which choose z-pass or z-fail
//!   themselves.
//!
//! Each GPU object's important options are documented where it is built.
//! Notes marked "wgpu:" are choices the API forces rather than choices the
//! algorithm makes.
//!
//! The frame is GEEB's virtual framebuffer: linear float light, BT.709
//! primaries, with wide gamut as negative components. The G-buffer pass
//! writes the ambient floor into it. The lights add up in a 4-byte target
//! of their own where the device can render one, added into the frame once
//! every light is in, or straight into the frame where it can't
//! (`Accumulation`). Its size and format come from the framebuffer's
//! texture, and the targets and pipelines that depend on them are rebuilt
//! by `reconfigure` when GEEB replaces it.
//!
//! There is no MSAA. A multisampled G-buffer multiplies its memory and
//! bandwidth by the sample count, and lighting it properly means shading
//! per sample, at least on edges. A larger render scale (GEEB's framebuffer
//! sizing) supersamples instead, with nothing here aware of it.

use std::ops::Range;

use crate::hull::ConvexHull;
use crate::material::Material;
use crate::shadow::{PointLight, ShadowVolume};
use crate::surface::{SurfaceMesh, Vertex};
use crate::volumes::{Counting, Part, VERTEX_SIZE, Volumes};
use geeb::wgpu::{self, util::DeviceExt};
use glam::{DVec3, Mat4};

/// Depth with 8-bit stencil, and reversed Z: near maps to 1 and infinity to
/// 0, so every depth test is `Greater`, not `Less`.
///
/// GEEB requests no optional features, so `Depth32FloatStencil8` is out of
/// reach; this is the depth-stencil format every adapter has. Its depth is
/// at least 24 bits, and which kind is the implementation's choice: 24-bit
/// fixed point on some GPUs (NVIDIA's, through wgpu on Vulkan), 32-bit float
/// on others. The lighting reads it back to place each pixel in the world,
/// so its precision is the lighting's too. Fixed point gains nothing from
/// reversed Z: with a near plane at 0.1, a depth step spans about
/// `z² × 6e-7`, 0.06 mm at 10 m and 2 mm at the far end of the mall's 60 m
/// hall, within the lighting's 1 cm box slack out to about 130 m.
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// The G-buffer's surface colour. sRGB, as 8 bits are plenty for a colour no
/// brighter than 1 when spent evenly to the eye.
const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The G-buffer's surface normal, mapped from -1..1 to 0..1. Ten bits a
/// component turn a normal by at most about a thousandth of a radian.
const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;

/// The lights' own accumulation target, with `Accumulation::Bt2020`: 4
/// bytes a pixel against the frame's 8, which every light's blend reads and
/// writes. Unsigned floats with 6, 6 and 5 bits of mantissa, so each blend
/// rounds to within about 1.5–3% of the value at any brightness, dark or
/// bright. Unsigned, so it can't hold the frame's BT.709 with wide gamut as
/// negatives; in linear BT.2020 every colour a display can show is
/// non-negative, so the lights add up in that.
const ACCUMULATION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg11b10Ufloat;

/// Modulates surface albedo by a low-contrast checkerboard in texture
/// space, to show UVs (and that the T-junction step leaves them intact).
/// Off, since the carpet shows them as well.
///
/// wgpu: passed to `scene.wgsl` as a pipeline-overridable constant
/// (`override CHECKERBOARD: bool`), set when each pipeline is created. The
/// shader compiler sees it as a constant and drops the unused branch, so
/// switching it costs nothing per pixel and needs no shader text edits.
const CHECKERBOARD: bool = false;

/// Pushes the side and back faces of shadow volumes away from the camera,
/// so where one meets a receiver at a depth tie, as a standing brush's side
/// faces meet the floor along its base, it consistently loses. The slope
/// term covers faces seen at grazing angles; too much detaches contact
/// shadows. Negative, because with reversed Z "farther" means smaller
/// depth.
///
/// The constant term is in units of the depth format's precision, so it
/// pushes further with fixed-point depth than with float. The clamp is in
/// depth units, so it is the same either way.
///
/// The clamp matters. Slope bias grows without limit as a face turns
/// edge-on, and there it is very sensitive to tiny differences between
/// nearly coplanar triangles. Two volumes meeting on a shared plane then get
/// visibly different offsets, and lit specks appear where their shadows
/// meet on a receiver, as on the plate the brick wall shadows. Clamping
/// caps steep faces at the same value.
const VOLUME_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { constant: -4, slope_scale: -1.0, clamp: -1e-6 };

/// As `VOLUME_BIAS`, for front caps, but with no clamp.
///
/// A front cap lies on its caster's lit face, and is drawn as different
/// triangles wherever the face gained corners from the T-junction step.
/// Elsewhere it's exactly the surface's triangles, fanned from the same
/// centre through the same f32 corners. At a glancing angle the face's depth
/// changes by far more than the clamp across a pixel, so the two
/// triangulations' rounding differs by more than the clamp, and the cap won
/// scattered pixels of its own face: shadow acne.
///
/// Unclamped, the slope term always covers that rounding. It comes almost
/// all from snapping vertex x and y to the subpixel grid, at least 4 bits
/// in Vulkan, which moves a triangle's depth by at most a sixteenth of the
/// face's depth change per pixel, `m`; two triangulations differ by at most
/// `m`/8, and the slope term pushes by `m`.
///
/// Caps need no clamp because they never need to win a depth test: a ray
/// that reaches a cap point meets the caster's own surface there first,
/// so the most a cap can do is tie. Pushing caps back any distance changes
/// no correct count.
const CAP_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState { clamp: 0.0, ..VOLUME_BIAS };

/// The highest stencil count the count view tells apart: each count up to
/// it adds one step of brightness, and anything above looks the same.
const SHOWN_COUNTS: u32 = 8;

/// Adds the source colour to the target, and keeps the target's alpha.
const ADDITIVE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Where the lights add up, chosen by what the device offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Accumulation {
    /// Straight into the frame, GEEB's `Rgba16Float` framebuffer. Where the
    /// device can't render `ACCUMULATION_FORMAT`.
    Frame,
    /// Into an `ACCUMULATION_FORMAT` target of the cart's own, in linear
    /// BT.2020, cleared after the G-buffer pass and added into the frame,
    /// back in BT.709, once every light is in.
    Bt2020,
}

impl Accumulation {
    /// The best the device offers. wgpu: `Rg11b10Ufloat` is renderable only
    /// with the optional `RG11B10UFLOAT_RENDERABLE` feature, which most
    /// adapters have, but a device has only the features it was created
    /// with.
    pub(crate) fn for_device(device: &wgpu::Device) -> Self {
        if device.features().contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE) { Self::Bt2020 } else { Self::Frame }
    }
}

/// Bytes per shadow-volume vertex: a position.
const VOLUME_VERTEX_SIZE: u64 = size_of::<[f32; 3]>() as u64;

/// Where one shadow volume lives in the volume buffer, in vertices.
#[derive(Clone)]
struct Slot {
    /// The slot's first vertex.
    start: u32,
    /// How many vertices the slot holds at most.
    capacity: u32,
    /// How many it holds now; 0 for no volume.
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

/// Bytes of `Light` in `deferred.wgsl`: four `vec4`s.
const LIGHT_SIZE: u64 = 64;

/// A light as `Light` in `deferred.wgsl` reads it. wgpu: uniform buffers
/// follow WGSL's layout rules, where a `vec3` takes 16 bytes, so every
/// field is padded to four floats. The box's minimum carries the falloff
/// radius in its padding.
fn light_uniform(light: &PointLight) -> Vec<u8> {
    let fields = [
        light.position.as_vec3().extend(1.0),
        light.colour.extend(1.0),
        light.box_min.as_vec3().extend(light.falloff_radius() as f32),
        light.box_max.as_vec3().extend(0.0),
    ];
    float_bytes(fields.iter().flat_map(glam::Vec4::to_array))
}

pub(crate) struct Renderer {
    /// Every brush face as triangle soup, drawn by the G-buffer pass: the
    /// level's, then each mover's, rewritten as it moves.
    surfaces: wgpu::Buffer,
    surface_count: u32,
    /// Per mover: its range of `surfaces`, in vertices. A mover is a box
    /// moved without turning, so its range never changes size.
    movers: Vec<Range<u32>>,
    /// The still volumes, as triangle soup of positions, one slot per light
    /// and brush; empty for every pair that moves.
    still: wgpu::Buffer,
    /// Per light, per brush: its still volume's slot in `still`.
    slots: Vec<Vec<Slot>>,
    /// A volume's bytes on their way to the queue, kept between writes.
    staging: Vec<u8>,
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
    accumulation: Accumulation,
    material: Material,
    pipelines: Pipelines,
    targets: Targets,
}

impl Renderer {
    /// Uploads the level and builds everything for rendering into
    /// `framebuffer`. `movers` holds each mover's surfaces where it starts,
    /// and `brushes` every brush, the movers' included, for the moving
    /// volumes, with `brush_moves` saying which are movers and `light_moves`
    /// which lights move: together they fix how much room the moving
    /// volumes get. `capacities`
    /// holds, per light and per brush, the most vertices that brush's still
    /// volume can have, 0 for every pair that moves. Every slot starts
    /// empty: write the still volumes with
    /// [`write_volume`](Self::write_volume).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &SurfaceMesh,
        movers: &[SurfaceMesh],
        brushes: &[ConvexHull],
        brush_moves: &[bool],
        light_moves: &[bool],
        capacities: &[Vec<u32>],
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
        let mut next = 0;
        let slots = capacities
            .iter()
            .map(|light| {
                light
                    .iter()
                    .map(|&capacity| {
                        let slot = Slot { start: next, capacity, len: 0, caps: 0 };
                        next += capacity;
                        slot
                    })
                    .collect()
            })
            .collect();
        let still = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("still shadow volumes"),
            // wgpu: a zero-sized buffer can't be bound, so it holds at least
            // one vertex.
            size: u64::from(next.max(1)) * VOLUME_VERTEX_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let moving = Volumes::new(device, brushes, brush_moves, light_moves);

        // Group 0 holds the camera in every pass. The G-buffer pass binds the
        // material at group 1; a light's shading pass binds the light at
        // group 1 and the G-buffer at group 2; the pass adding the
        // accumulation into the frame binds it alone, at group 3, so it can
        // share `deferred.wgsl` with the shading.
        let camera_layout = uniform_layout(device, "camera layout", wgpu::ShaderStages::VERTEX_FRAGMENT);
        let light_layout = uniform_layout(device, "light layout", wgpu::ShaderStages::FRAGMENT);
        let gbuffer_layout = gbuffer_layout(device);
        let accumulation_layout = accumulation_layout(device);
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: size_of::<[f32; 32]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = uniform_group(device, &camera_layout, &camera);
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
        let light_groups = light_buffers.iter().map(|buffer| uniform_group(device, &light_layout, buffer)).collect();

        let accumulation = Accumulation::for_device(device);
        let targets = Targets::new(device, framebuffer, &gbuffer_layout, &accumulation_layout, accumulation);
        let material = Material::new(device, queue);
        let pipelines = Pipelines::new(
            device,
            &Layouts {
                camera: &camera_layout,
                light: &light_layout,
                gbuffer: &gbuffer_layout,
                material: &material.layout,
                accumulation: &accumulation_layout,
            },
            &targets,
            accumulation,
        );

        Self {
            surfaces,
            surface_count: triangles.len() as u32,
            movers: mover_ranges,
            still,
            slots,
            staging: Vec::new(),
            moving,
            camera,
            camera_layout,
            camera_group,
            light_buffers,
            light_groups,
            light_layout,
            gbuffer_layout,
            accumulation_layout,
            accumulation,
            material,
            pipelines,
            targets,
        }
    }

    /// Where the lights add up, as chosen for this device.
    pub(crate) const fn accumulation(&self) -> Accumulation {
        self.accumulation
    }

    /// Writes the still `volume` into light `light`'s slot for brush
    /// `brush`, or empties the slot for `None`. One queue write, of this volume only.
    /// The front cap's triangles come first, so the cap can be drawn with
    /// its own bias.
    ///
    /// A volume too large for its slot is dropped with a warning, and its
    /// shadow goes missing; the slot capacities rule that out.
    pub(crate) fn write_volume(
        &mut self,
        queue: &wgpu::Queue,
        light: usize,
        brush: usize,
        volume: Option<&ShadowVolume>,
    ) {
        self.staging.clear();
        let mut caps = 0;
        if let Some(ShadowVolume { hull, cap_faces }) = volume {
            caps = hull.face_triangles(0..*cap_faces).count() as u32 * 3;
            for position in hull.triangles().flatten() {
                for value in position.as_vec3().to_array() {
                    self.staging.extend(value.to_ne_bytes());
                }
            }
        }
        let slot = &mut self.slots[light][brush];
        let len = (self.staging.len() as u64 / VOLUME_VERTEX_SIZE) as u32;
        if len > slot.capacity {
            log::warn!(
                "shadows: light {light}'s volume for brush {brush} has {len} vertices, over its {}",
                slot.capacity
            );
            slot.len = 0;
            slot.caps = 0;
            return;
        }
        slot.len = len;
        slot.caps = caps;
        if len > 0 {
            queue.write_buffer(&self.still, u64::from(slot.start) * VOLUME_VERTEX_SIZE, &self.staging);
        }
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

    /// Rebuilds everything that depends on the framebuffer, after GEEB
    /// replaced it: the targets matching its size, and the pipelines
    /// matching its format.
    pub(crate) fn reconfigure(&mut self, device: &wgpu::Device, framebuffer: &wgpu::Texture) {
        self.targets =
            Targets::new(device, framebuffer, &self.gbuffer_layout, &self.accumulation_layout, self.accumulation);
        self.pipelines = Pipelines::new(
            device,
            &Layouts {
                camera: &self.camera_layout,
                light: &self.light_layout,
                gbuffer: &self.gbuffer_layout,
                material: &self.material.layout,
                accumulation: &self.accumulation_layout,
            },
            &self.targets,
            self.accumulation,
        );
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
        // wgpu: queue writes land before the encoder that follows them is
        // submitted, so every pass of this frame sees them.
        let camera = view_proj.to_cols_array().into_iter().chain(view_proj.inverse().to_cols_array());
        queue.write_buffer(&self.camera, 0, &float_bytes(camera));
        for (buffer, light) in self.light_buffers.iter().zip(lights) {
            queue.write_buffer(buffer, 0, &light_uniform(light));
        }
        Frame { renderer: self, queue, encoder, framebuffer }
    }
}

/// One frame being recorded into GEEB's encoder, which GEEB submits.
pub(crate) struct Frame<'a> {
    renderer: &'a Renderer,
    queue: &'a wgpu::Queue,
    encoder: &'a mut wgpu::CommandEncoder,
    framebuffer: &'a wgpu::TextureView,
}

impl<'a> Frame<'a> {
    /// Builds the moving volumes for this frame, with `lights` as they are
    /// now, seen by an eye at `eye` whose near-plane rectangle has corners
    /// `near`. A compute pass, before any render pass reads them.
    pub(crate) fn build_volumes(&mut self, lights: &[PointLight], eye: DVec3, near: [DVec3; 4]) {
        self.renderer.moving.build(self.queue, self.encoder, lights, eye, near);
    }

    /// The G-buffer pass: draws every surface once, laying down depth,
    /// albedo and normals for the lighting, and the ambient floor into the
    /// frame. Then clears the lights' accumulation, if they have one.
    pub(crate) fn gbuffer(&mut self) {
        let r = self.renderer;
        let target = |view, load| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })
        };
        let clear = wgpu::LoadOp::Clear(wgpu::Color::BLACK);
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("g-buffer"),
            color_attachments: &[
                target(self.framebuffer, clear),
                target(&r.targets.albedo, clear),
                target(&r.targets.normal, clear),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                // Each light clears it for itself.
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.gbuffer);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(1, &r.material.group, &[]);
        pass.set_vertex_buffer(0, r.surfaces.slice(..));
        pass.draw(0..r.surface_count, 0..1);
        drop(pass);

        // wgpu: an empty pass clears its targets like any other.
        if let Some((accumulation, _)) = &r.targets.accumulation {
            self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear accumulation"),
                color_attachments: &[target(accumulation, clear)],
                ..Default::default()
            });
        }
    }

    /// With `Accumulation::Bt2020`, adds the lights' accumulation into the
    /// frame, back in BT.709, once every light is in: one fullscreen pass.
    pub(crate) fn add_accumulation(&mut self) {
        let r = self.renderer;
        let Some((_, group)) = &r.targets.accumulation else {
            return;
        };
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("add accumulation"),
            color_attachments: &[Some(frame_attachment(self.framebuffer))],
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.composite);
        pass.set_bind_group(3, group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Where the lights add up: the accumulation target, or the frame.
    /// Borrowed for the frame's lifetime rather than from `self`, so a pass
    /// can begin on the encoder while it's held.
    const fn light_target(&self) -> &'a wgpu::TextureView {
        match &self.renderer.targets.accumulation {
            Some((accumulation, _)) => accumulation,
            None => self.framebuffer,
        }
    }

    /// Counts light `light`'s volumes into a fresh stencil, inside
    /// `scissor`: its still volumes for the brushes at `z_pass` and `z_fail`,
    /// then its moving volumes, four indirect draws. Returns how many
    /// triangles each batch of still volumes drew; the moving ones' counts
    /// stay on the GPU. A pass with no colour target, as counting writes
    /// none, and it keeps the count for the pass that reads it next.
    pub(crate) fn count_volumes(
        &mut self,
        light: usize,
        scissor: [u32; 4],
        z_pass: &[usize],
        z_fail: &[usize],
    ) -> (u32, u32) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("count volumes"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                // Depth from the G-buffer pass is what volumes test
                // against; it's only read.
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
            }),
            ..Default::default()
        });
        set_scissor(&mut pass, scissor);
        pass.set_bind_group(0, &r.camera_group, &[]);
        // Compared against by nothing here, but the volume pipelines' stencil
        // state reads it (`NEVER_RUNS`).
        pass.set_stencil_reference(0);

        // Still: every cap, then every side, per batch: two pipeline
        // switches each, not two per volume.
        pass.set_vertex_buffer(0, r.still.slice(..));
        let slots = &r.slots[light];
        let mut triangles = [0, 0];
        for (batch, (brushes, counting)) in
            [(z_pass, Counting::ZPass), (z_fail, Counting::ZFail)].into_iter().enumerate()
        {
            let counter = &r.pipelines.still;
            for (part, range) in [(Part::Caps, Slot::caps as fn(&Slot) -> Range<u32>), (Part::Sides, Slot::sides)] {
                pass.set_pipeline(counter.get(counting, part));
                for &brush in brushes {
                    let range = range(&slots[brush]);
                    if !range.is_empty() {
                        triangles[batch] += range.len() as u32 / 3;
                        pass.draw(range, 0..1);
                    }
                }
            }
        }

        // Moving: the compute pass filled the light's four draws.
        pass.set_vertex_buffer(0, r.moving.vertices.slice(..));
        pass.set_index_buffer(r.moving.indices.slice(..), wgpu::IndexFormat::Uint32);
        for counting in [Counting::ZPass, Counting::ZFail] {
            for part in Part::ALL {
                pass.set_pipeline(r.pipelines.moving.get(counting, part));
                pass.draw_indexed_indirect(&r.moving.draws, Volumes::draw_offset(light, counting, part));
            }
        }
        (triangles[0], triangles[1])
    }

    /// A pass that reads the stencil count, adding into the lights' target
    /// when `to_lights`, or else the frame, inside `scissor`: depth and
    /// stencil only read, so the G-buffer's depth can be sampled at the same
    /// time.
    fn read_count_pass(&mut self, label: &str, to_lights: bool, scissor: [u32; 4]) -> wgpu::RenderPass<'_> {
        let r = self.renderer;
        let target = if to_lights { self.light_target() } else { self.framebuffer };
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(frame_attachment(target))],
            depth_stencil_attachment: Some(read_only(&r.targets.depth)),
            ..Default::default()
        });
        set_scissor(&mut pass, scissor);
        pass
    }

    /// Shades light `light` from the G-buffer wherever its count is zero,
    /// adding into the lights' target.
    pub(crate) fn shade(&mut self, light: usize, scissor: [u32; 4]) {
        let r = self.renderer;
        let mut pass = self.read_count_pass("shade light", true, scissor);
        pass.set_pipeline(&r.pipelines.shade);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(1, &r.light_groups[light], &[]);
        pass.set_bind_group(2, &r.targets.gbuffer_group, &[]);
        pass.set_stencil_reference(0);
        pass.draw(0..3, 0..1);
    }

    /// Shows the stencil count as a heatmap over the frame, in place of the
    /// light: each pixel is brighter the more of the light's volumes it lies
    /// inside, up to [`SHOWN_COUNTS`].
    ///
    /// Stencil can only be compared, not read, so this draws a full-screen
    /// triangle once per count k, passing where the count is at least k.
    pub(crate) fn show_count(&mut self, scissor: [u32; 4]) {
        let r = self.renderer;
        let mut pass = self.read_count_pass("show count", false, scissor);
        pass.set_pipeline(&r.pipelines.count);
        pass.set_bind_group(0, &r.camera_group, &[]);
        for k in 1..=SHOWN_COUNTS {
            pass.set_stencil_reference(k);
            pass.draw(0..3, 0..1);
        }
    }

    /// Draws shadow volumes over the frame as a debug view: the still ones
    /// in `still`, each batch a light, the brushes whose volumes to draw,
    /// and how they were counted, then the moving volumes of every light in
    /// `lights`. Every face adds its colour, with no depth test, so
    /// brightness shows how much volume covers each pixel and colour shows
    /// the counting: green for z-pass, red for z-fail.
    pub(crate) fn debug_volumes(&mut self, still: &[(usize, Vec<usize>, Counting)], lights: &[usize]) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug volumes"),
            color_attachments: &[Some(frame_attachment(self.framebuffer))],
            ..Default::default()
        });
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_vertex_buffer(0, r.still.slice(..));
        for (light, brushes, counting) in still {
            pass.set_pipeline(r.pipelines.still.debug(*counting));
            for &brush in brushes {
                let range = r.slots[*light][brush].range();
                if !range.is_empty() {
                    pass.draw(range, 0..1);
                }
            }
        }
        pass.set_vertex_buffer(0, r.moving.vertices.slice(..));
        pass.set_index_buffer(r.moving.indices.slice(..), wgpu::IndexFormat::Uint32);
        for counting in [Counting::ZPass, Counting::ZFail] {
            pass.set_pipeline(r.pipelines.moving.debug(counting));
            for &light in lights {
                for part in Part::ALL {
                    pass.draw_indexed_indirect(&r.moving.draws, Volumes::draw_offset(light, counting, part));
                }
            }
        }
    }

    /// Debug overlay: darkens every surface polygon's sides over the frame,
    /// so individual brushes show, with a break at every corner, including
    /// those the T-junction step inserted. Draws the surfaces again, depth
    /// `Equal` against the G-buffer pass, so only visible sides darken.
    pub(crate) fn edges(&mut self) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("edges"),
            color_attachments: &[Some(frame_attachment(self.framebuffer))],
            depth_stencil_attachment: Some(read_only(&r.targets.depth)),
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.edges);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_vertex_buffer(0, r.surfaces.slice(..));
        pass.draw(0..r.surface_count, 0..1);
    }
}

fn set_scissor(pass: &mut wgpu::RenderPass<'_>, [x, y, width, height]: [u32; 4]) {
    pass.set_scissor_rect(x, y, width, height);
}

/// A colour target as a pass attachment, kept and added to: the frame, or
/// the lights' accumulation.
const fn frame_attachment(framebuffer: &wgpu::TextureView) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view: framebuffer,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
    }
}

/// The depth-stencil target, depth and stencil both only read.
///
/// wgpu: a texture can be sampled in a pass that also uses it as its
/// depth-stencil attachment only if the attachment is read-only, which
/// leaving out both aspects' operations declares.
const fn read_only(depth: &wgpu::TextureView) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: None, stencil_ops: None }
}

/// The render targets, sized to the framebuffer, and the G-buffer's bind
/// group, which holds them.
struct Targets {
    /// The framebuffer's format, which every pipeline writing the frame
    /// targets.
    frame_format: wgpu::TextureFormat,
    depth: wgpu::TextureView,
    albedo: wgpu::TextureView,
    normal: wgpu::TextureView,
    gbuffer_group: wgpu::BindGroup,
    /// With `Accumulation::Bt2020`, the lights' accumulation target, and the
    /// group the pass adding it into the frame reads it through.
    accumulation: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    /// What the shading pipeline writes: the frame's format, or
    /// `ACCUMULATION_FORMAT`.
    light_format: wgpu::TextureFormat,
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        framebuffer: &wgpu::Texture,
        layout: &wgpu::BindGroupLayout,
        accumulation_layout: &wgpu::BindGroupLayout,
        accumulation: Accumulation,
    ) -> Self {
        let size = framebuffer.size();
        // Every target is drawn to and then read by the lighting.
        let target = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let view = |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_texture = target("depth", DEPTH_FORMAT);
        let albedo = view(&target("albedo", ALBEDO_FORMAT));
        let normal = view(&target("normal", NORMAL_FORMAT));
        // wgpu: a depth-stencil texture is bound for sampling through a view
        // of its depth alone.
        let depth_only = depth_texture
            .create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
        let entry =
            |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
        let gbuffer_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("g-buffer"),
            layout,
            entries: &[entry(0, &albedo), entry(1, &normal), entry(2, &depth_only)],
        });
        let accumulation = (accumulation == Accumulation::Bt2020).then(|| {
            let target = view(&target("light accumulation", ACCUMULATION_FORMAT));
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("light accumulation"),
                layout: accumulation_layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&target) }],
            });
            (target, group)
        });
        let light_format = if accumulation.is_some() { ACCUMULATION_FORMAT } else { framebuffer.format() };
        Self {
            frame_format: framebuffer.format(),
            depth: view(&depth_texture),
            albedo,
            normal,
            gbuffer_group,
            accumulation,
            light_format,
        }
    }
}

fn uniform_layout(device: &wgpu::Device, label: &str, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

fn uniform_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("uniform group"),
        layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    })
}

/// The G-buffer as the lighting reads it: albedo, normal and depth, each
/// read texel by texel with `textureLoad`, so with no filtering and no
/// sampler.
fn gbuffer_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let colour = wgpu::TextureSampleType::Float { filterable: false };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("g-buffer layout"),
        entries: &[texture(0, colour), texture(1, colour), texture(2, wgpu::TextureSampleType::Depth)],
    })
}

/// The lights' accumulation as the pass adding it into the frame reads it,
/// texel by texel.
fn accumulation_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("accumulation layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    })
}

/// The pipelines that count one kind of volume, and draw it for the debug
/// view.
struct Counters {
    /// Caps and the rest, with z-pass then z-fail. Both faces drawn (front
    /// faces add, back faces subtract, or the reverse for z-fail); depth
    /// tested but never written; no fragment stage; `CAP_BIAS` for caps and
    /// `VOLUME_BIAS` for the rest.
    count: [[wgpu::RenderPipeline; 2]; 2],
    /// Debug view: the volumes added into the frame, green for z-pass and
    /// red for z-fail. Both faces drawn, no depth-stencil attachment.
    debug: [wgpu::RenderPipeline; 2],
}

impl Counters {
    const fn get(&self, counting: Counting, part: Part) -> &wgpu::RenderPipeline {
        &self.count[counting as usize][part as usize]
    }

    const fn debug(&self, counting: Counting) -> &wgpu::RenderPipeline {
        &self.debug[counting as usize]
    }
}

/// Every pipeline of the frame.
struct Pipelines {
    /// Depth test `Greater` with depth writes on, back faces culled: lays
    /// down the frame's depth. Writes ambient to the frame and the surface
    /// to the G-buffer.
    gbuffer: wgpu::RenderPipeline,
    /// The still volumes: positions, from their slots.
    still: Counters,
    /// The moving volumes: homogeneous positions, indexed, from the compute
    /// shader's draws.
    moving: Counters,
    /// A fullscreen triangle shading one light from the G-buffer where the
    /// stencil count is 0, added into the lights' target.
    shade: wgpu::RenderPipeline,
    /// With `Accumulation::Bt2020`: a fullscreen triangle adding the lights'
    /// accumulation into the frame.
    composite: wgpu::RenderPipeline,
    /// Debug view: a fullscreen triangle added into the frame where the
    /// stencil count is at least the reference. Depth test `Always`, so the
    /// background shows its count too.
    count: wgpu::RenderPipeline,
    /// Debug overlay: surfaces again, depth test `Equal` against the
    /// G-buffer pass, so a line on a surface is exactly as deep as the
    /// surface. Alpha blended dark into the frame, which keeps its alpha.
    edges: wgpu::RenderPipeline,
}

/// The bind group layouts the pipelines are built against.
struct Layouts<'a> {
    camera: &'a wgpu::BindGroupLayout,
    light: &'a wgpu::BindGroupLayout,
    gbuffer: &'a wgpu::BindGroupLayout,
    material: &'a wgpu::BindGroupLayout,
    accumulation: &'a wgpu::BindGroupLayout,
}

/// What differs between the frame's pipelines.
struct Spec<'a> {
    label: &'a str,
    module: &'a wgpu::ShaderModule,
    layout: &'a wgpu::PipelineLayout,
    vertex: &'a str,
    /// `None` for a pipeline that makes its own vertices.
    vertex_layout: Option<wgpu::VertexBufferLayout<'a>>,
    /// The fragment entry point, or `None` for a pass with no colour target.
    fragment: Option<&'a str>,
    /// Values for the shader's `override` constants, by name.
    overrides: &'a [(&'a str, f64)],
    targets: Vec<wgpu::ColorTargetState>,
    cull: Option<wgpu::Face>,
    /// `None` for a pipeline used in a pass without depth and stencil.
    depth_stencil: Option<wgpu::DepthStencilState>,
}

fn build(device: &wgpu::Device, spec: Spec<'_>) -> wgpu::RenderPipeline {
    let buffers: Vec<_> = spec.vertex_layout.into_iter().map(Some).collect();
    let targets: Vec<_> = spec.targets.into_iter().map(Some).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(spec.label),
        layout: Some(spec.layout),
        vertex: wgpu::VertexState {
            module: spec.module,
            entry_point: Some(spec.vertex),
            buffers: &buffers,
            compilation_options: wgpu::PipelineCompilationOptions { constants: spec.overrides, ..Default::default() },
        },
        primitive: wgpu::PrimitiveState { cull_mode: spec.cull, ..Default::default() },
        depth_stencil: spec.depth_stencil,
        multisample: wgpu::MultisampleState::default(),
        fragment: spec.fragment.map(|entry_point| wgpu::FragmentState {
            module: spec.module,
            entry_point: Some(entry_point),
            targets: &targets,
            compilation_options: wgpu::PipelineCompilationOptions { constants: spec.overrides, ..Default::default() },
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Depth and stencil state for a pipeline.
const fn depth_stencil(
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    stencil: wgpu::StencilState,
    bias: wgpu::DepthBiasState,
) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(depth_write),
        depth_compare: Some(depth_compare),
        stencil,
        bias,
    }
}

/// A colour target of `format`, blended by `blend`, writing `write_mask`.
const fn colour(
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
) -> wgpu::ColorTargetState {
    wgpu::ColorTargetState { format, blend, write_mask }
}

impl Pipelines {
    fn new(device: &wgpu::Device, layouts: &Layouts<'_>, targets: &Targets, accumulation: Accumulation) -> Self {
        let scene = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let deferred = device.create_shader_module(wgpu::include_wgsl!("deferred.wgsl"));
        let layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let scene_layout = layout("scene layout", &[Some(layouts.camera)]);
        // Only the G-buffer pass samples the material.
        let surface_pipeline_layout = layout("g-buffer layout", &[Some(layouts.camera), Some(layouts.material)]);
        let lighting_layout =
            layout("lighting layout", &[Some(layouts.camera), Some(layouts.light), Some(layouts.gbuffer)]);
        // wgpu: groups the shader doesn't use are left out, as `None`.
        let composite_layout = layout("composite layout", &[None, None, None, Some(layouts.accumulation)]);

        let surface_layout = wgpu::VertexBufferLayout {
            array_stride: (Vertex::FLOATS * size_of::<f32>()) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2],
        };
        let still_layout = wgpu::VertexBufferLayout {
            array_stride: VOLUME_VERTEX_SIZE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        };
        // Homogeneous: `w` is 0 for the far vertices at infinity.
        let moving_layout = wgpu::VertexBufferLayout {
            array_stride: VERTEX_SIZE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4],
        };

        let checkerboard = ("CHECKERBOARD", f64::from(u8::from(CHECKERBOARD)));
        let scene_overrides = [checkerboard];
        let z_fail_overrides = [checkerboard, ("DEBUG_Z_FAIL", 1.0)];
        let frame = targets.frame_format;
        let all = wgpu::ColorWrites::ALL;

        let counters = |vertex: &str, vertex_layout: &wgpu::VertexBufferLayout<'_>| {
            let count = |label, stencil, bias| {
                build(
                    device,
                    Spec {
                        label,
                        module: &scene,
                        layout: &scene_layout,
                        vertex,
                        vertex_layout: Some(vertex_layout.clone()),
                        fragment: None,
                        overrides: &scene_overrides,
                        targets: Vec::new(),
                        cull: None,
                        depth_stencil: Some(depth_stencil(false, wgpu::CompareFunction::Greater, stencil, bias)),
                    },
                )
            };
            // The debug view of the volumes draws into the frame, in a pass
            // of its own with no depth-stencil attachment.
            let debug = |label, overrides| {
                build(
                    device,
                    Spec {
                        label,
                        module: &scene,
                        layout: &scene_layout,
                        vertex,
                        vertex_layout: Some(vertex_layout.clone()),
                        fragment: Some("fs_debug_volume"),
                        overrides,
                        targets: vec![colour(frame, Some(ADDITIVE), all)],
                        cull: None,
                        depth_stencil: None,
                    },
                )
            };
            Counters {
                count: [
                    [
                        count("caps, z-pass", z_pass_stencil(), CAP_BIAS),
                        count("volumes, z-pass", z_pass_stencil(), VOLUME_BIAS),
                    ],
                    [
                        count("caps, z-fail", z_fail_stencil(), CAP_BIAS),
                        count("volumes, z-fail", z_fail_stencil(), VOLUME_BIAS),
                    ],
                ],
                debug: [
                    debug("debug volumes, z-pass", &scene_overrides),
                    debug("debug volumes, z-fail", &z_fail_overrides),
                ],
            }
        };

        let bt2020 = ("ACCUMULATE_BT2020", f64::from(u8::from(accumulation == Accumulation::Bt2020)));
        Self {
            gbuffer: build(
                device,
                Spec {
                    label: "g-buffer",
                    module: &scene,
                    layout: &surface_pipeline_layout,
                    vertex: "vs_surface",
                    vertex_layout: Some(surface_layout.clone()),
                    fragment: Some("fs_gbuffer"),
                    overrides: &scene_overrides,
                    // Replace blending: the G-buffer pass writes every target
                    // first.
                    targets: vec![
                        colour(frame, None, all),
                        colour(ALBEDO_FORMAT, None, all),
                        colour(NORMAL_FORMAT, None, all),
                    ],
                    cull: Some(wgpu::Face::Back),
                    depth_stencil: Some(depth_stencil(
                        true,
                        wgpu::CompareFunction::Greater,
                        wgpu::StencilState::default(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
            still: counters("vs_volume", &still_layout),
            moving: counters("vs_moving_volume", &moving_layout),
            shade: build(
                device,
                Spec {
                    label: "shade light",
                    module: &deferred,
                    layout: &lighting_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_shade"),
                    overrides: &[bt2020],
                    targets: vec![colour(targets.light_format, Some(ADDITIVE), all)],
                    cull: None,
                    depth_stencil: Some(depth_stencil(
                        false,
                        wgpu::CompareFunction::Always,
                        stencil_equal_zero(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
            composite: build(
                device,
                Spec {
                    label: "add accumulation",
                    module: &deferred,
                    layout: &composite_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_composite"),
                    overrides: &[],
                    targets: vec![colour(frame, Some(ADDITIVE), all)],
                    cull: None,
                    depth_stencil: None,
                },
            ),
            count: build(
                device,
                Spec {
                    label: "count",
                    module: &scene,
                    layout: &scene_layout,
                    vertex: "vs_fullscreen",
                    vertex_layout: None,
                    fragment: Some("fs_count"),
                    overrides: &scene_overrides,
                    targets: vec![colour(frame, Some(ADDITIVE), all)],
                    cull: None,
                    depth_stencil: Some(depth_stencil(
                        false,
                        wgpu::CompareFunction::Always,
                        stencil_at_least_reference(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
            edges: build(
                device,
                Spec {
                    label: "edges",
                    module: &scene,
                    layout: &scene_layout,
                    vertex: "vs_surface",
                    vertex_layout: Some(surface_layout),
                    fragment: Some("fs_edges"),
                    overrides: &scene_overrides,
                    targets: vec![colour(
                        frame,
                        Some(wgpu::BlendState {
                            color: wgpu::BlendState::ALPHA_BLENDING.color,
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::Zero,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        all,
                    )],
                    cull: Some(wgpu::Face::Back),
                    depth_stencil: Some(depth_stencil(
                        false,
                        wgpu::CompareFunction::Equal,
                        wgpu::StencilState::default(),
                        wgpu::DepthBiasState::default(),
                    )),
                },
            ),
        }
    }
}

/// The volume pipelines' stencil `fail_op`. Their stencil test is `Always`,
/// so it never fails and this never runs.
///
/// wgpu: on Vulkan every pipeline declares the stencil reference as dynamic
/// state, but wgpu only sets it for pipelines whose stencil state reads it,
/// so the validation layer reports every volume draw as using an unset
/// reference. `Replace` reads it, so wgpu sets it and the report goes.
const NEVER_RUNS: wgpu::StencilOperation = wgpu::StencilOperation::Replace;

/// Z-pass: count volume faces in front of the visible surface, i.e. those
/// that pass the depth test. Front faces add one, back faces subtract one.
/// Cheap, because hidden volume fragments are rejected early, but only
/// correct when the eye is outside the volume and the near plane does not
/// cut it.
///
/// Wrapping, not clamping, ops: with overlapping volumes a back face can
/// arrive before its front face and take the count below zero for a while.
fn z_pass_stencil() -> wgpu::StencilState {
    let face = |pass_op| wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: NEVER_RUNS,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op,
    };
    wgpu::StencilState {
        front: face(wgpu::StencilOperation::IncrementWrap),
        back: face(wgpu::StencilOperation::DecrementWrap),
        read_mask: 0xff,
        write_mask: 0xff,
    }
}

/// Z-fail ("Carmack's reverse"): count volume faces behind the visible
/// surface, i.e. those that fail the depth test. Back faces add one, front
/// faces subtract one. Correct wherever the eye is, as long as volumes are
/// closed and nothing behind the surface is clipped: every volume is a
/// closed hull, and the far plane is at infinity.
fn z_fail_stencil() -> wgpu::StencilState {
    let face = |depth_fail_op| wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Always,
        fail_op: NEVER_RUNS,
        depth_fail_op,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState {
        front: face(wgpu::StencilOperation::DecrementWrap),
        back: face(wgpu::StencilOperation::IncrementWrap),
        read_mask: 0xff,
        write_mask: 0xff,
    }
}

/// Pass only where the count equals the reference, 0: outside every
/// volume. Read-only. A fullscreen pass lights each pixel once, so unlike a
/// forward light pass drawing surfaces, two coplanar faces can't both add
/// the light.
const fn stencil_equal_zero() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0x00 }
}

/// Pass only where the count is at least the reference. Read-only.
///
/// wgpu: the comparison puts the reference first, so `LessEqual` passes
/// where reference <= count.
const fn stencil_at_least_reference() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::LessEqual,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0x00 }
}
