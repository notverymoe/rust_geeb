//! The wgpu side of the cart: buffers, render targets, pipelines and
//! passes. `main.rs` drives it one algorithm step at a time through `Frame`
//! and `LightPass`.
//!
//! Each GPU object's important options are documented where it is built.
//! Notes marked "wgpu:" are choices the API forces rather than choices the
//! algorithm makes.
//!
//! The frame is GEEB's virtual framebuffer: linear float light, so blending
//! happens in linear space. Its size and format come from the framebuffer's
//! texture, and the targets and pipelines that depend on them are rebuilt
//! by `reconfigure` when GEEB replaces it.

use std::ops::Range;

use crate::gpu_timer::{GpuTimer, Step};
use crate::material::{Maps, Material};
use crate::shadow::{PointLight, ShadowVolume};
use crate::surface::{SurfaceMesh, Vertex};
use geeb::wgpu::{self, util::DeviceExt};
use glam::Mat4;

/// Depth with 8-bit stencil, and reversed Z: near maps to 1 and infinity to
/// 0, so every depth test is `Greater`, not `Less`.
///
/// `Depth32FloatStencil8` is an optional feature, which this cart doesn't ask
/// for; this is the depth-stencil format every adapter has. Its depth is
/// at least 24 bits, and which kind is the implementation's choice: 24-bit
/// fixed point on some GPUs, 32-bit float on others. Reversed Z only evens
/// out depth error with float depth; with fixed point the error grows with
/// the square of distance, as it would without it: 0.2 mm at 17 m, 0.65 at
/// 33, across the room, and 2 at 60, the mall's length. Neighbouring shadow
/// volumes overlap by a millimetre a metre past their edges.
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// Samples per pixel for the frame and depth-stencil targets; 1
/// disables MSAA. Depth and stencil are per sample, so volumes count per
/// sample and the light writes only the samples that pass: shadow edges
/// are antialiased like geometry edges, with no change to the algorithm.
/// With MSAA the frame is a multisampled target of the cart's own,
/// resolved into the framebuffer once, when the frame finishes.
const SAMPLE_COUNT: u32 = 1;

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
/// faces meet the floor along its base, it consistently loses. The slope term covers faces seen at
/// grazing angles; too much detaches contact shadows. Negative, because
/// with reversed Z "farther" means smaller depth.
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
/// triangles wherever the face gained corners from the T-junction step or
/// the light's box clipped the cap. At a glancing angle the face's depth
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

/// How a batch of shadow volumes is counted into stencil.
#[derive(Clone, Copy)]
pub(crate) enum Counting {
    ZPass,
    ZFail,
}

/// Bytes per shadow-volume vertex: a position.
const VOLUME_VERTEX_SIZE: u64 = size_of::<[f32; 3]>() as u64;

/// Packs floats into bytes, in the order the GPU reads them.
fn float_bytes(floats: impl IntoIterator<Item = f32>) -> Vec<u8> {
    floats.into_iter().flat_map(f32::to_ne_bytes).collect()
}

/// A light as `Light` in `scene.wgsl` reads it. wgpu: uniform buffers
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

pub(crate) struct Renderer {
    /// Every brush face as triangle soup, drawn by the base pass and again
    /// by every light: the level's, then each mover's, rewritten as it
    /// moves.
    surfaces: wgpu::Buffer,
    surface_count: u32,
    /// Per mover: its range of `surfaces`, in vertices. A mover is a box
    /// moved without turning, so its range never changes size.
    movers: Vec<Range<u32>>,
    /// Every light's shadow volumes, as triangle soup of positions, in one
    /// slot per light and brush. A rebuilt volume is written into its own
    /// slot, so a moving light rewrites only its own volumes, one write
    /// each, and the rest of the buffer stays as it is.
    volumes: wgpu::Buffer,
    /// Per light, per brush: its volume's slot in `volumes`.
    slots: Vec<Vec<Slot>>,
    /// A volume's bytes on their way to the queue, kept between writes.
    staging: Vec<u8>,
    /// The camera's transform, rewritten each frame.
    camera: wgpu::Buffer,
    camera_layout: wgpu::BindGroupLayout,
    camera_group: wgpu::BindGroup,
    /// Each light's uniform, rewritten when the light moves.
    light_buffers: Vec<wgpu::Buffer>,
    light_layout: wgpu::BindGroupLayout,
    light_groups: Vec<wgpu::BindGroup>,
    material: Material,
    pipelines: Pipelines,
    targets: Targets,
}

impl Renderer {
    /// Uploads the level and builds everything for rendering into
    /// `framebuffer`. `movers` holds each mover's surfaces where it starts.
    /// `capacities` holds, per light and per brush, the most vertices that
    /// brush's volume can have, in the order of `lights`. Every slot starts
    /// empty: write the volumes with [`write_volume`](Self::write_volume).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &SurfaceMesh,
        movers: &[SurfaceMesh],
        lights: &[PointLight],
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
        let volume_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow volumes"),
            // wgpu: a zero-sized buffer can't be bound, so it holds at least
            // one vertex.
            size: u64::from(next.max(1)) * VOLUME_VERTEX_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Group 0 holds the camera, group 1 the light, group 2 the
        // material. Splitting them lets a frame bind the camera and the
        // material once a pass, and swap only the light.
        let camera_layout = uniform_layout(device, "camera layout");
        let light_layout = uniform_layout(device, "light layout");
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: size_of::<[f32; 16]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera_group = uniform_group(device, &camera_layout, &camera);
        let light_buffers: Vec<wgpu::Buffer> = lights
            .iter()
            .map(|light| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("light"),
                    contents: &light_uniform(light),
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                })
            })
            .collect();
        let light_groups = light_buffers.iter().map(|buffer| uniform_group(device, &light_layout, buffer)).collect();

        let material = Material::new(device, queue);
        let targets = Targets::new(device, framebuffer);
        let pipelines = Pipelines::new(device, &camera_layout, &light_layout, &material.layout, &targets);

        Self {
            surfaces,
            surface_count: triangles.len() as u32,
            movers: mover_ranges,
            volumes: volume_buffer,
            slots,
            staging: Vec::new(),
            camera,
            camera_layout,
            camera_group,
            light_buffers,
            light_layout,
            light_groups,
            material,
            pipelines,
            targets,
        }
    }

    /// Writes `volume` into light `light`'s slot for brush `brush`, or
    /// empties the slot for `None`. One queue write, of this volume only.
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
            queue.write_buffer(&self.volumes, u64::from(slot.start) * VOLUME_VERTEX_SIZE, &self.staging);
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

    /// Rewrites light `index`'s uniform from `light`.
    pub(crate) fn write_light(&self, queue: &wgpu::Queue, index: usize, light: &PointLight) {
        queue.write_buffer(&self.light_buffers[index], 0, &light_uniform(light));
    }

    /// Gives every surface the material's `maps`, once they're loaded.
    pub(crate) fn set_maps(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, maps: &Maps) {
        self.material.set_maps(device, queue, maps);
    }

    /// Rebuilds everything that depends on the framebuffer, after GEEB
    /// replaced it: the targets matching its size, and the pipelines
    /// matching its format.
    pub(crate) fn reconfigure(&mut self, device: &wgpu::Device, framebuffer: &wgpu::Texture) {
        self.targets = Targets::new(device, framebuffer);
        self.pipelines =
            Pipelines::new(device, &self.camera_layout, &self.light_layout, &self.material.layout, &self.targets);
    }

    /// Begins a frame seen through `view_proj`, recorded into `encoder` and
    /// drawn into `framebuffer`, with `timer` timing its passes.
    pub(crate) fn begin_frame<'a>(
        &'a self,
        queue: &wgpu::Queue,
        encoder: &'a mut wgpu::CommandEncoder,
        timer: &'a mut GpuTimer,
        framebuffer: &'a wgpu::TextureView,
        view_proj: Mat4,
    ) -> Frame<'a> {
        // wgpu: queue writes land before the encoder that follows them is
        // submitted, so every pass of this frame sees the new transform.
        queue.write_buffer(&self.camera, 0, &float_bytes(view_proj.to_cols_array()));
        timer.begin();
        Frame { renderer: self, encoder, timer, framebuffer }
    }
}

/// One frame being recorded into GEEB's encoder, which GEEB submits.
pub(crate) struct Frame<'a> {
    renderer: &'a Renderer,
    encoder: &'a mut wgpu::CommandEncoder,
    timer: &'a mut GpuTimer,
    framebuffer: &'a wgpu::TextureView,
}

impl Frame<'_> {
    /// Ends the frame. With MSAA, resolves the frame into the framebuffer:
    /// once, here, rather than by every pass that writes it. A resolve
    /// reads every sample of the whole target, whatever the pass drew, so
    /// resolving per pass cost a full-target read and write per light.
    /// The multisampled frame isn't needed after the resolve, as the next
    /// frame's base pass clears it, so it's discarded.
    pub(crate) fn finish(self) {
        if let Some(multisampled) = &self.renderer.targets.multisampled {
            // wgpu: an empty pass resolves at its end like any other.
            self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: multisampled,
                    depth_slice: None,
                    resolve_target: Some(self.framebuffer),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Discard },
                })],
                timestamp_writes: self.timer.render(Step::Resolve),
                ..Default::default()
            });
        }
        self.timer.finish(self.encoder);
    }

    /// Draws every surface once: depth for the whole frame, plus ambient.
    pub(crate) fn base_pass(&mut self) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("base"),
            color_attachments: &[Some(
                r.targets.frame_attachment(self.framebuffer, wgpu::LoadOp::Clear(wgpu::Color::BLACK)),
            )],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                // The base pass leaves stencil alone; each light pass
                // clears it for itself.
                stencil_ops: None,
            }),
            timestamp_writes: self.timer.render(Step::Base),
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.base);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(2, &r.material.group, &[]);
        // wgpu: every group the pipeline layout declares must be bound,
        // even though the ambient shader never reads the light.
        pass.set_bind_group(1, &r.light_groups[0], &[]);
        pass.set_vertex_buffer(0, r.surfaces.slice(..));
        pass.draw(0..r.surface_count, 0..1);
    }

    /// Begins light `light`'s pass, adding into the frame, with a fresh
    /// stencil count. Everything is clipped to `scissor`.
    pub(crate) fn light_pass(&mut self, light: usize, scissor: [u32; 4]) -> LightPass<'_> {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("light"),
            color_attachments: &[Some(r.targets.frame_attachment(self.framebuffer, wgpu::LoadOp::Load))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                // Depth from the base pass is what volumes and the light
                // test against; it is kept for the next light.
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                // Clearing on load resets the count for this light, and
                // nothing reads it after the pass.
                stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
            }),
            timestamp_writes: self.timer.render(Step::Lights),
            ..Default::default()
        });
        let [x, y, width, height] = scissor;
        pass.set_scissor_rect(x, y, width, height);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(2, &r.material.group, &[]);
        pass.set_bind_group(1, &r.light_groups[light], &[]);
        // Compared against by the light pipeline's stencil test.
        pass.set_stencil_reference(0);
        LightPass { renderer: r, pass, slots: &r.slots[light] }
    }

    /// Draws shadow volumes over the frame as a debug view: each batch is
    /// a light, the brushes whose volumes to draw, and how they were
    /// counted. Every face of every volume adds its colour, with no depth
    /// test, so brightness shows how much volume covers each pixel and
    /// colour shows the counting: green for z-pass, red for z-fail.
    pub(crate) fn debug_volumes(&mut self, batches: &[(usize, Vec<usize>, Counting)]) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("debug volumes"),
            color_attachments: &[Some(r.targets.frame_attachment(self.framebuffer, wgpu::LoadOp::Load))],
            timestamp_writes: self.timer.render(Step::Overlay),
            ..Default::default()
        });
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(2, &r.material.group, &[]);
        pass.set_vertex_buffer(0, r.volumes.slice(..));
        for (light, brushes, counting) in batches {
            let pipeline = match counting {
                Counting::ZPass => &r.pipelines.debug_volumes_z_pass,
                Counting::ZFail => &r.pipelines.debug_volumes_z_fail,
            };
            pass.set_pipeline(pipeline);
            // wgpu: bound because the layout declares it; nothing reads it.
            pass.set_bind_group(1, &r.light_groups[*light], &[]);
            for &brush in brushes {
                let range = r.slots[*light][brush].range();
                if !range.is_empty() {
                    pass.draw(range, 0..1);
                }
            }
        }
    }

    /// Debug overlay: darkens every surface polygon's sides over the frame,
    /// so individual brushes show, with a break at every corner, including
    /// those the T-junction step inserted. Draws the surfaces again, depth
    /// `Equal` against the base pass, so only visible sides darken.
    pub(crate) fn edges(&mut self) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("edges"),
            color_attachments: &[Some(r.targets.frame_attachment(self.framebuffer, wgpu::LoadOp::Load))],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: self.timer.render(Step::Overlay),
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.edges);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(2, &r.material.group, &[]);
        // wgpu: bound because the layout declares it; nothing reads it.
        pass.set_bind_group(1, &r.light_groups[0], &[]);
        pass.set_vertex_buffer(0, r.surfaces.slice(..));
        pass.draw(0..r.surface_count, 0..1);
    }
}

/// One light's pass: count shadow volumes into stencil, then shade.
pub(crate) struct LightPass<'a> {
    renderer: &'a Renderer,
    pass: wgpu::RenderPass<'a>,
    /// This light's volume slots, by brush.
    slots: &'a [Slot],
}

impl LightPass<'_> {
    /// Adds this light's volumes for the brushes at `brushes` to the stencil
    /// count, and returns how many triangles that drew. Batches of either
    /// kind can be drawn in any order, because addition commutes.
    pub(crate) fn count_volumes(&mut self, brushes: &[usize], counting: Counting) -> u32 {
        if brushes.is_empty() {
            return 0;
        }
        let r = self.renderer;
        let (caps, sides) = match counting {
            Counting::ZPass => (&r.pipelines.caps_z_pass, &r.pipelines.volumes_z_pass),
            Counting::ZFail => (&r.pipelines.caps_z_fail, &r.pipelines.volumes_z_fail),
        };
        self.pass.set_vertex_buffer(0, r.volumes.slice(..));
        let mut vertices = 0;
        // Every cap, then every side: two pipeline switches, not two per
        // volume.
        for (pipeline, part) in [(caps, Slot::caps as fn(&Slot) -> Range<u32>), (sides, Slot::sides)] {
            self.pass.set_pipeline(pipeline);
            for &brush in brushes {
                let range = part(&self.slots[brush]);
                if !range.is_empty() {
                    vertices += range.len() as u32;
                    self.pass.draw(range, 0..1);
                }
            }
        }
        vertices / 3
    }

    /// Shades the light on every visible surface whose count is zero.
    pub(crate) fn shade_unshadowed(&mut self) {
        let r = self.renderer;
        self.pass.set_pipeline(&r.pipelines.light);
        self.pass.set_vertex_buffer(0, r.surfaces.slice(..));
        self.pass.draw(0..r.surface_count, 0..1);
    }

    /// Shows the stencil count as a heatmap, in place of the light: each
    /// pixel is brighter the more of this light's volumes it lies inside,
    /// up to [`SHOWN_COUNTS`].
    ///
    /// Stencil can only be compared, not read, so this draws a full-screen
    /// triangle once per count k, passing where the count is at least k.
    pub(crate) fn show_count(&mut self) {
        let r = self.renderer;
        self.pass.set_pipeline(&r.pipelines.count);
        for k in 1..=SHOWN_COUNTS {
            self.pass.set_stencil_reference(k);
            self.pass.draw(0..3, 0..1);
        }
    }
}

/// The render targets, sized to the framebuffer.
struct Targets {
    /// The framebuffer's format, which every pipeline writing the frame
    /// targets.
    frame_format: wgpu::TextureFormat,
    /// The multisampled frame, with MSAA on. Without it, passes write the
    /// framebuffer directly.
    multisampled: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
}

impl Targets {
    fn new(device: &wgpu::Device, framebuffer: &wgpu::Texture) -> Self {
        let size = framebuffer.size();
        let target = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: SAMPLE_COUNT,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            frame_format: framebuffer.format(),
            multisampled: (SAMPLE_COUNT > 1)
                .then(|| target("frame", framebuffer.format(), wgpu::TextureUsages::empty())),
            depth: target("depth", DEPTH_FORMAT, wgpu::TextureUsages::empty()),
        }
    }

    /// The frame as a pass attachment: the multisampled frame with MSAA,
    /// resolved by `Frame::finish`, or the framebuffer itself without.
    const fn frame_attachment<'a>(
        &'a self,
        framebuffer: &'a wgpu::TextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) -> wgpu::RenderPassColorAttachment<'a> {
        let view = match &self.multisampled {
            Some(multisampled) => multisampled,
            None => framebuffer,
        };
        wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        }
    }
}

fn uniform_layout(device: &wgpu::Device, label: &str) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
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

/// Every pipeline of the frame. The scene pipelines share one shader module
/// and one transform, so depth is bit-identical across them; they differ
/// in depth, stencil, blend and target state.
struct Pipelines {
    /// Depth test `Greater` with depth writes on, back faces culled: lays
    /// down the frame's depth. Writes ambient to the frame target.
    base: wgpu::RenderPipeline,
    /// Volumes' side and back faces, z-pass stencil ops. Both faces drawn
    /// (front faces add, back faces subtract); depth tested but never
    /// written; no colour written; `VOLUME_BIAS` applied.
    volumes_z_pass: wgpu::RenderPipeline,
    /// As `volumes_z_pass`, with z-fail stencil ops.
    volumes_z_fail: wgpu::RenderPipeline,
    /// As `volumes_z_pass`, for front caps, with `CAP_BIAS`.
    caps_z_pass: wgpu::RenderPipeline,
    /// As `volumes_z_fail`, for front caps, with `CAP_BIAS`.
    caps_z_fail: wgpu::RenderPipeline,
    /// Depth test `Equal` against the base pass, so only the visible
    /// surface shades; stencil test equal to 0, so only unshadowed points
    /// do, then incremented, so each sample is shaded once
    /// (`stencil_shade_once`). Added into the frame.
    light: wgpu::RenderPipeline,
    /// Debug view: volumes added into the frame, green. Both faces drawn,
    /// no depth-stencil attachment.
    debug_volumes_z_pass: wgpu::RenderPipeline,
    /// As `debug_volumes_z_pass`, red.
    debug_volumes_z_fail: wgpu::RenderPipeline,
    /// Debug view: a fullscreen triangle added into the frame where the
    /// stencil count is at least the reference. Depth test
    /// `Always`, so the background shows its count too.
    count: wgpu::RenderPipeline,
    /// Debug overlay: surfaces again, depth test `Equal` against the base
    /// pass like the light pipeline, so a line on a surface is exactly as
    /// deep as the surface. Alpha blended dark into the frame, which keeps
    /// its alpha.
    edges: wgpu::RenderPipeline,
}

/// The per-pipeline choices that differ between scene pipelines.
struct ScenePipeline<'a> {
    label: &'a str,
    vertex: &'a str,
    /// `None` for a pipeline that makes its own vertices.
    vertex_layout: Option<wgpu::VertexBufferLayout<'a>>,
    fragment: &'a str,
    /// Values for the shader's `override` constants, by name.
    overrides: &'a [(&'a str, f64)],
    cull: Option<wgpu::Face>,
    target: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    write_mask: wgpu::ColorWrites,
    /// `None` for a pipeline used in a pass without depth and stencil.
    depth_stencil: Option<wgpu::DepthStencilState>,
}

/// Depth and stencil state for a scene pipeline.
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

impl Pipelines {
    fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        light_layout: &wgpu::BindGroupLayout,
        material_layout: &wgpu::BindGroupLayout,
        targets: &Targets,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene layout"),
            bind_group_layouts: &[Some(camera_layout), Some(light_layout), Some(material_layout)],
            immediate_size: 0,
        });
        let surface_layout = wgpu::VertexBufferLayout {
            array_stride: (Vertex::FLOATS * size_of::<f32>()) as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2],
        };
        let volume_layout = wgpu::VertexBufferLayout {
            array_stride: VOLUME_VERTEX_SIZE,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        };

        let checkerboard = ("CHECKERBOARD", f64::from(u8::from(CHECKERBOARD)));
        let scene_overrides = [checkerboard];
        let z_fail_overrides = [checkerboard, ("DEBUG_Z_FAIL", 1.0)];

        let build = |p: ScenePipeline| {
            let buffers: Vec<_> = p.vertex_layout.into_iter().map(Some).collect();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(p.label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(p.vertex),
                    buffers: &buffers,
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                primitive: wgpu::PrimitiveState { cull_mode: p.cull, ..Default::default() },
                depth_stencil: p.depth_stencil,
                multisample: wgpu::MultisampleState { count: SAMPLE_COUNT, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(p.fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: p.target,
                        blend: p.blend,
                        write_mask: p.write_mask,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: p.overrides,
                        ..Default::default()
                    },
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        // wgpu: a pipeline used in a pass with a colour attachment must
        // declare a matching colour target and so needs a fragment stage,
        // even when it writes no colour. The volume pipelines use
        // `fs_none` with an empty write mask.
        let volumes = |label, stencil, bias| ScenePipeline {
            label,
            vertex: "vs_volume",
            vertex_layout: Some(volume_layout.clone()),
            fragment: "fs_none",
            overrides: &scene_overrides,
            cull: None,
            target: targets.frame_format,
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
            depth_stencil: Some(depth_stencil(false, wgpu::CompareFunction::Greater, stencil, bias)),
        };

        // The debug view of the volumes draws into the frame, in a pass of
        // its own with no depth-stencil attachment.
        let debug_volumes = |label, overrides| ScenePipeline {
            label,
            vertex: "vs_volume",
            vertex_layout: Some(volume_layout.clone()),
            fragment: "fs_debug_volume",
            overrides,
            cull: None,
            target: targets.frame_format,
            blend: Some(ADDITIVE),
            write_mask: wgpu::ColorWrites::ALL,
            depth_stencil: None,
        };

        Self {
            // Replace blending for the base pipeline, which writes the frame
            // first; every light adds to it.
            base: build(ScenePipeline {
                label: "base",
                vertex: "vs_surface",
                vertex_layout: Some(surface_layout.clone()),
                fragment: "fs_ambient",
                overrides: &scene_overrides,
                cull: Some(wgpu::Face::Back),
                target: targets.frame_format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
                depth_stencil: Some(depth_stencil(
                    true,
                    wgpu::CompareFunction::Greater,
                    wgpu::StencilState::default(),
                    wgpu::DepthBiasState::default(),
                )),
            }),
            volumes_z_pass: build(volumes("volumes, z-pass", z_pass_stencil(), VOLUME_BIAS)),
            volumes_z_fail: build(volumes("volumes, z-fail", z_fail_stencil(), VOLUME_BIAS)),
            caps_z_pass: build(volumes("caps, z-pass", z_pass_stencil(), CAP_BIAS)),
            caps_z_fail: build(volumes("caps, z-fail", z_fail_stencil(), CAP_BIAS)),
            light: build(ScenePipeline {
                label: "light",
                vertex: "vs_surface",
                vertex_layout: Some(surface_layout.clone()),
                fragment: "fs_light",
                overrides: &scene_overrides,
                cull: Some(wgpu::Face::Back),
                target: targets.frame_format,
                blend: Some(ADDITIVE),
                write_mask: wgpu::ColorWrites::ALL,
                depth_stencil: Some(depth_stencil(
                    false,
                    wgpu::CompareFunction::Equal,
                    stencil_shade_once(),
                    wgpu::DepthBiasState::default(),
                )),
            }),
            debug_volumes_z_pass: build(debug_volumes("debug volumes, z-pass", &scene_overrides)),
            debug_volumes_z_fail: build(debug_volumes("debug volumes, z-fail", &z_fail_overrides)),
            count: build(ScenePipeline {
                label: "count",
                vertex: "vs_fullscreen",
                vertex_layout: None,
                fragment: "fs_count",
                overrides: &scene_overrides,
                cull: None,
                target: targets.frame_format,
                blend: Some(ADDITIVE),
                write_mask: wgpu::ColorWrites::ALL,
                depth_stencil: Some(depth_stencil(
                    false,
                    wgpu::CompareFunction::Always,
                    stencil_at_least_reference(),
                    wgpu::DepthBiasState::default(),
                )),
            }),
            edges: build(ScenePipeline {
                label: "edges",
                vertex: "vs_surface",
                vertex_layout: Some(surface_layout),
                fragment: "fs_edges",
                overrides: &scene_overrides,
                cull: Some(wgpu::Face::Back),
                target: targets.frame_format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendState::ALPHA_BLENDING.color,
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                }),
                write_mask: wgpu::ColorWrites::ALL,
                depth_stencil: Some(depth_stencil(
                    false,
                    wgpu::CompareFunction::Equal,
                    wgpu::StencilState::default(),
                    wgpu::DepthBiasState::default(),
                )),
            }),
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
/// closed, which the light box guarantees here.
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
/// volume. Then increment it, so each sample is shaded once.
///
/// The light adds into the frame, and where two coplanar faces both pass
/// the depth test `Equal`, as hidden faces between bricks can along a
/// shared edge, it would add twice. The second fails here instead. Nothing
/// reads the count after shading, and the next light clears it.
const fn stencil_shade_once() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::IncrementClamp,
    };
    wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0xff }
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
