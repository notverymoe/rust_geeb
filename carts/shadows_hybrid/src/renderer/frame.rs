//! One frame's passes, recorded into GEEB's encoder, which GEEB submits.
//! The cart calls them in this order:
//!
//! 1. [`build_volumes`](Frame::build_volumes): the moving volumes, one
//!    compute dispatch.
//! 2. [`gbuffer`](Frame::gbuffer): every surface once, laying down depth,
//!    albedo and normals, and the ambient floor into the frame.
//! 3. [`query_lights`](Frame::query_lights): each light's box against that
//!    depth, read back for frames to come (`occlusion.rs`).
//! 4. Per light, inside the screen rectangle its box covers:
//!    [`count_volumes`](Frame::count_volumes) into a fresh stencil, then
//!    [`pile_mask`](Frame::pile_mask) at half resolution, if set, and
//!    [`shade`](Frame::shade) where the count is zero.
//! 5. [`add_accumulation`](Frame::add_accumulation): the lights into the
//!    frame.
//! 6. The debug views and the edge overlay, over everything.
//! 7. [`finish`](Frame::finish).
//!
//! A light's passes are *scissored* to the screen rectangle its box covers:
//! a scissor rectangle drops every fragment outside it before anything
//! else runs, so a small light far away costs only its few pixels.
//!
//! Each light clears the stencil and counts afresh, as one count can't
//! hold two lights' shadows. With 8 bits it wraps after 255, so a point
//! inside 256 of one light's volumes would read lit; no scene here comes
//! close.

use std::ops::Range;

use super::occlusion::BOX_VERTICES;
use super::{Renderer, Slot, Step};
use crate::lights::PointLight;
use crate::settings;
use crate::volumes::extrude::Volumes;
use crate::volumes::{Counting, Part};
use geeb::wgpu;
use glam::DVec3;

/// The highest stencil count the count view tells apart: each count up to
/// it adds one step of brightness, and anything above looks the same.
const SHOWN_COUNTS: u32 = 8;

/// One frame being recorded.
pub(crate) struct Frame<'a> {
    pub(super) renderer: &'a Renderer,
    pub(super) queue: &'a wgpu::Queue,
    pub(super) encoder: &'a mut wgpu::CommandEncoder,
    pub(super) framebuffer: &'a wgpu::TextureView,
}

impl<'a> Frame<'a> {
    pub(super) const fn new(
        renderer: &'a Renderer,
        queue: &'a wgpu::Queue,
        encoder: &'a mut wgpu::CommandEncoder,
        framebuffer: &'a wgpu::TextureView,
    ) -> Self {
        Self { renderer, queue, encoder, framebuffer }
    }

    /// Builds the moving volumes for this frame, with `lights` as they are
    /// now, seen by an eye at `eye` whose near-plane rectangle has corners
    /// `near`. A compute pass, before any render pass reads them.
    pub(crate) fn build_volumes(&mut self, lights: &[PointLight], eye: DVec3, near: [DVec3; 4]) {
        self.renderer.moving.build(self.queue, self.encoder, lights, eye, near);
    }

    /// The G-buffer pass: draws every surface once, laying down depth,
    /// albedo and normals for the lighting, and the ambient floor into the
    /// frame. Then clears the lights' accumulation.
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
                target(&r.targets.geometry, clear),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &r.targets.depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
                // Each light clears it for itself.
                stencil_ops: None,
            }),
            timestamp_writes: r.timer.pass(Step::GBuffer, None),
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.gbuffer);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(1, &r.material.group, &[]);
        pass.set_vertex_buffer(0, r.surfaces.slice(..));
        pass.draw(0..r.surface_count, 0..1);
        // The trash piles wear the same material, projected along all three
        // axes.
        pass.set_pipeline(&r.pipelines.gbuffer_pile);
        for (mesh, len) in r.piles.meshes() {
            pass.set_vertex_buffer(0, mesh.slice(..));
            pass.draw(0..len, 0..1);
        }
        // So do the balls out of them, in their own frames, casting nothing.
        if r.ball_count > 0 {
            pass.set_pipeline(&r.pipelines.gbuffer_ball);
            pass.set_vertex_buffer(0, r.ball_mesh.slice(..));
            pass.set_vertex_buffer(1, r.ball_instances.slice(..));
            pass.draw(0..r.ball_vertices, 0..r.ball_count);
        }
        drop(pass);

        // wgpu: an empty pass clears its targets like any other.
        self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear accumulation"),
            color_attachments: &[target(&r.targets.accumulation, clear)],
            ..Default::default()
        });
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
            timestamp_writes: r.timer.pass(Step::Count, Some(light)),
            ..Default::default()
        });
        set_scissor(&mut pass, scissor);
        pass.set_bind_group(0, &r.camera_group, &[]);
        // Compared against by nothing, but the volume pipelines' stencil
        // state reads it (`NEVER_RUNS` in `pipelines.rs`).
        pass.set_stencil_reference(0);

        // Still: every cap, then every side, per batch: two pipeline
        // switches each, not two per volume.
        pass.set_vertex_buffer(0, r.still.slice(..));
        let slots = &r.slots[light];
        let mut triangles = [0, 0];
        for (batch, (brushes, counting)) in
            [(z_pass, Counting::ZPass), (z_fail, Counting::ZFail)].into_iter().enumerate()
        {
            for (part, range) in [(Part::Caps, Slot::caps as fn(&Slot) -> Range<u32>), (Part::Sides, Slot::sides)] {
                pass.set_pipeline(r.pipelines.still.get(counting, part));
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

    /// With pile shadows at half resolution, finds light `light`'s, if any
    /// pile is in its list: one pass over the half-resolution rectangle
    /// under `scissor`, testing each 2×2 block's top-left pixel and keeping
    /// its depth beside the answer, for the shading to upsample by.
    pub(crate) fn pile_mask(&mut self, light: usize, scissor: [u32; 4]) {
        let r = self.renderer;
        if !settings::get().pile_half || r.piles.range(light)[1] == 0 {
            return;
        }
        let [x, y, width, height] = scissor;
        let (x0, y0) = (x / 2, y / 2);
        let (x1, y1) = ((x + width).div_ceil(2), (y + height).div_ceil(2));
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("pile shadow mask"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &r.pile_shading.mask,
                depth_slice: None,
                resolve_target: None,
                // Lit everywhere, at no depth, past the rectangle's edge.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 1.0, g: 0.0, b: 0.0, a: 0.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: r.timer.pass(Step::PileMask, Some(light)),
            ..Default::default()
        });
        pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
        pass.set_pipeline(&r.pipelines.pile_mask);
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(1, &r.light_groups[light], &[]);
        pass.set_bind_group(2, &r.targets.gbuffer_group, &[]);
        pass.set_bind_group(3, &r.pile_shading.mask_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Shades light `light` from the G-buffer wherever its count is zero,
    /// adding into the lights' target, through the light's box: only the
    /// pixels whose surfaces could lie inside it. `eye_near` says whether the
    /// eye is inside or near the box, which draws its far side instead of its
    /// near side.
    pub(crate) fn shade(&mut self, light: usize, scissor: [u32; 4], eye_near: bool) {
        let r = self.renderer;
        let mut pass = self.read_count_pass("shade light", true, scissor, r.timer.pass(Step::Shade, Some(light)));
        pass.set_bind_group(0, &r.camera_group, &[]);
        pass.set_bind_group(1, &r.light_groups[light], &[]);
        pass.set_bind_group(2, &r.targets.gbuffer_group, &[]);
        pass.set_bind_group(3, &r.pile_shading.shade_group, &[]);
        pass.set_stencil_reference(0);
        pass.set_pipeline(&r.pipelines.shade[usize::from(eye_near)]);
        pass.set_vertex_buffer(0, r.occlusion.boxes.slice(..));
        let start = light as u32 * BOX_VERTICES;
        pass.draw(start..start + BOX_VERTICES, 0..1);
    }

    /// Adds the lights' accumulation into the frame, back in BT.709, once
    /// every light is in: one fullscreen pass.
    pub(crate) fn add_accumulation(&mut self) {
        let r = self.renderer;
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("add accumulation"),
            color_attachments: &[Some(frame_attachment(self.framebuffer))],
            ..Default::default()
        });
        pass.set_pipeline(&r.pipelines.composite);
        pass.set_bind_group(3, &r.targets.accumulation_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// A pass that reads the stencil count, adding into the lights' target
    /// when `to_lights`, or else the frame, inside `scissor`: depth and
    /// stencil only read, so the G-buffer's depth can be sampled at the same
    /// time.
    fn read_count_pass(
        &mut self,
        label: &str,
        to_lights: bool,
        scissor: [u32; 4],
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> wgpu::RenderPass<'_> {
        let r = self.renderer;
        let target = if to_lights { &r.targets.accumulation } else { self.framebuffer };
        let mut pass = self.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(frame_attachment(target))],
            depth_stencil_attachment: Some(read_only(&r.targets.depth)),
            timestamp_writes: timestamps,
            ..Default::default()
        });
        set_scissor(&mut pass, scissor);
        pass
    }

    /// Shows the stencil count as a heatmap over the frame, in place of the
    /// light: each pixel is brighter the more of the light's volumes it lies
    /// inside, up to [`SHOWN_COUNTS`].
    ///
    /// Stencil can only be compared, not read, so this draws a full-screen
    /// triangle once per count k, passing where the count is at least k.
    pub(crate) fn show_count(&mut self, scissor: [u32; 4]) {
        let r = self.renderer;
        let mut pass = self.read_count_pass("show count", false, scissor, None);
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

    /// Ends the frame's recording: resolves its timestamps and copies them
    /// for reading back.
    pub(crate) fn finish(self) {
        self.renderer.timer.finish(self.encoder);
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
pub(super) const fn read_only(depth: &wgpu::TextureView) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment { view: depth, depth_ops: None, stencil_ops: None }
}
