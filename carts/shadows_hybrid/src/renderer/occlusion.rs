//! Each light's box, which its shading draws through, and light occlusion
//! culling.
//!
//! # Shading through the box
//!
//! A light lights only what's inside its box, so its shading pass draws the
//! box itself, as twelve triangles, and runs the shader only on pixels the
//! box covers whose surface could lie inside it: behind the box's near
//! faces, or, from inside the box, in front of its far faces. Every pixel
//! outside is skipped by the depth test before the shader runs.
//!
//! # Occlusion culling
//!
//! An *occlusion query* counts how many samples of a set of draws pass the
//! depth test. After the G-buffer pass, each light's box is drawn against
//! its depth under a query, writing nothing: a box no sample of passed is
//! hidden behind the scene, so is everything it lights, and the light is
//! skipped, counting and shading both. A query's result comes back a frame
//! or more late, like any read from the GPU (`timer.rs`), so a light
//! coming into view can show up that much late. A jump of the camera forgets
//! every result ([`forget`](Occlusion::forget)), as they're of somewhere
//! else, so the first frame after it draws every light.
//!
//! A pixel the light reaches lies inside its box, so the ray from the eye
//! to it enters the box first, through a face in front of the pixel's
//! depth, unless the eye is inside the box or the near plane cuts the face
//! away. Lights the eye is near (`NEAR_MARGIN`) are therefore never
//! queried, and count as seen. Boxes are grown by `GROWTH`, past the
//! lighting's own slack, so a surface lying on a box face, as a ceiling over
//! a shop lamp does, isn't a depth tie with it.
//!
//! Web builds don't cull: wgpu 31.0.1 doesn't pass a render pass's occlusion
//! query set to the browser, which then rejects the queries. With no results
//! no light is ever hidden, so every light is drawn.
//!
//! The same boxes shade each light ([`Frame::shade`]).

use std::cell::RefCell;

use super::frame::read_only;
use super::timer::{Readback, Step};
use super::{Frame, VOLUME_VERTEX_SIZE, pipelines};
use crate::lights::PointLight;
use geeb::wgpu;
use glam::{DVec3, Vec3};

/// How far each box is grown, in metres: twice the lighting's 1 cm slack.
const GROWTH: f64 = 0.02;

/// How near the eye may come to a grown box, in metres, before the light
/// counts as seen without a query: the near plane's corners lie under 0.2 m
/// from the eye at any field of view the cart uses.
pub(crate) const NEAR_MARGIN: f64 = 0.5;

/// Vertices per box: two triangles a face.
pub(super) const BOX_VERTICES: u32 = 36;

/// Each face of a box as its corners in order around it, a corner's bits
/// choosing max over min for x, y and z.
const FACES: [[usize; 4]; 6] = [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]];

pub(super) struct Occlusion {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: Readback,
    /// Every light's grown box as triangles, rewritten each frame.
    pub(super) boxes: wgpu::Buffer,
    pipeline: wgpu::RenderPipeline,
    /// Per light, whether the latest result showed its box hidden.
    hidden: Vec<bool>,
    /// The lights queried this frame, in query order, and those of the
    /// frame being read back.
    queried: RefCell<Vec<usize>>,
    in_flight: RefCell<Vec<usize>>,
    /// Whether the results on their way back are from before the last
    /// [`forget`](Self::forget), so they aren't used.
    stale: bool,
    /// Frames drawn, and the lights shown and skipped over them, since the
    /// last report.
    frames: u32,
    shown: u64,
    skipped: u64,
}

impl Occlusion {
    pub(super) fn new(device: &wgpu::Device, camera: &wgpu::BindGroupLayout, lights: usize) -> Self {
        let count = lights.max(1) as u32;
        let pipeline = pipelines::occlusion(device, camera);
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false })
        };
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("occlusion"),
                ty: wgpu::QueryType::Occlusion,
                count,
            }),
            resolve: buffer(
                "occlusion resolved",
                u64::from(count) * 8,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: Readback::new(device, "occlusion readback", u64::from(count) * 8),
            boxes: buffer(
                "occlusion boxes",
                u64::from(count * BOX_VERTICES) * VOLUME_VERTEX_SIZE,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            pipeline,
            hidden: vec![false; lights],
            queried: RefCell::new(Vec::new()),
            in_flight: RefCell::new(Vec::new()),
            stale: false,
            frames: 0,
            shown: 0,
            skipped: 0,
        }
    }

    /// Writes every light's grown box, as `lights` are now, wound
    /// counter-clockwise seen from outside. The queries use them, and so
    /// does shading through the boxes.
    pub(super) fn begin(&self, queue: &wgpu::Queue, lights: &[PointLight]) {
        let mut bytes = Vec::with_capacity(lights.len() * BOX_VERTICES as usize * 12);
        for light in lights {
            let (min, max) = grown(light);
            let centre = (min + max) * 0.5;
            let corner = |i: usize| {
                Vec3::new(
                    if i & 1 == 0 { min.x } else { max.x },
                    if i & 2 == 0 { min.y } else { max.y },
                    if i & 4 == 0 { min.z } else { max.z },
                )
            };
            for face in FACES {
                let quad = face.map(corner);
                // Counter-clockwise from outside is a normal pointing away
                // from the box's centre.
                let normal = (quad[1] - quad[0]).cross(quad[2] - quad[0]);
                let outward = (quad[0] + quad[2]) * 0.5 - centre;
                let order = if normal.dot(outward) > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
                for index in order {
                    bytes.extend(quad[index].to_array().into_iter().flat_map(f32::to_ne_bytes));
                }
            }
        }
        queue.write_buffer(&self.boxes, 0, &bytes);
        self.queried.borrow_mut().clear();
    }

    /// Whether `light`'s latest result showed it hidden.
    pub(super) fn hidden(&self, light: usize) -> bool {
        self.hidden.get(light).copied().unwrap_or(false)
    }

    /// Forgets every result, those still on their way back included, so every
    /// light is drawn until new ones arrive. For when the camera jumps, as
    /// what was hidden from where it was says nothing of where it is.
    pub(super) fn forget(&mut self) {
        self.hidden.fill(false);
        self.stale = !self.readback.is_idle();
    }

    /// Notes a frame drawing `shown` lights and skipping `skipped`.
    pub(super) const fn note(&mut self, shown: usize, skipped: usize) {
        self.frames += 1;
        self.shown += shown as u64;
        self.skipped += skipped as u64;
    }

    /// Takes a result read back, if one has arrived.
    pub(super) fn poll(&mut self) {
        let lights = self.in_flight.borrow();
        let Some(bytes) = self.readback.poll(lights.len() as u64 * 8) else {
            return;
        };
        if std::mem::take(&mut self.stale) {
            return;
        }
        self.hidden.fill(false);
        for (&light, samples) in lights.iter().zip(bytes.as_chunks::<8>().0) {
            self.hidden[light] = u64::from_ne_bytes(*samples) == 0;
        }
    }

    /// Logs how many lights were skipped since the last report.
    pub(super) fn report(&mut self, label: &str) {
        if self.frames > 0 {
            let per_frame = |n: u64| n as f64 / f64::from(self.frames);
            log::info!(
                "shadows: occlusion {label}: {:.1} lights drawn and {:.1} skipped a frame",
                per_frame(self.shown),
                per_frame(self.skipped),
            );
        }
        self.restart();
    }

    /// Starts the count of lights drawn and skipped afresh.
    pub(super) const fn restart(&mut self) {
        self.frames = 0;
        self.shown = 0;
        self.skipped = 0;
    }
}

/// `light`'s box, grown by `GROWTH`, as `(min, max)`.
fn grown(light: &PointLight) -> (Vec3, Vec3) {
    ((light.box_min - GROWTH).as_vec3(), (light.box_max + GROWTH).as_vec3())
}

/// Whether the eye at `eye` is too near `light`'s grown box for a query to
/// tell anything.
pub(crate) fn eye_near(light: &PointLight, eye: DVec3) -> bool {
    let margin = GROWTH + NEAR_MARGIN;
    eye.cmpge(light.box_min - margin).all() && eye.cmple(light.box_max + margin).all()
}

impl Frame<'_> {
    /// Queries whether any sample of each light in `lights` passes the depth
    /// test against the G-buffer pass's depth, if this frame's results can
    /// be read back. Does nothing on web, as above.
    pub(crate) fn query_lights(&mut self, lights: &[usize]) {
        let r = self.renderer;
        let o = &r.occlusion;
        if cfg!(target_arch = "wasm32") || !o.readback.is_idle() || lights.is_empty() {
            return;
        }
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("occlusion"),
            color_attachments: &[],
            depth_stencil_attachment: Some(read_only(&r.targets.depth)),
            occlusion_query_set: Some(&o.set),
            timestamp_writes: r.timer.pass(Step::Occlusion, None),
            ..Default::default()
        });
        pass.set_pipeline(&o.pipeline);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_vertex_buffer(0, o.boxes.slice(..));
        for (query, &light) in lights.iter().enumerate() {
            pass.begin_occlusion_query(query as u32);
            let start = light as u32 * BOX_VERTICES;
            pass.draw(start..start + BOX_VERTICES, 0..1);
            pass.end_occlusion_query();
        }
        drop(pass);
        let bytes = lights.len() as u64 * 8;
        self.encoder.resolve_query_set(&o.set, 0..lights.len() as u32, &o.resolve, 0);
        self.encoder.copy_buffer_to_buffer(&o.resolve, 0, &o.readback.buffer, 0, bytes);
        *o.in_flight.borrow_mut() = lights.to_vec();
        o.readback.copied();
    }
}
