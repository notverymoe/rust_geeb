//! The frame, step by step:
//!
//! 1. Write what moved since the last frame: the flashlight, with the
//!    camera, and the trash balls out of their piles.
//! 2. Build the moving volumes: one compute dispatch, which picks z-pass or
//!    z-fail for each as the CPU does for the still ones below.
//! 3. G-buffer pass: every surface once, laying down depth, albedo and the
//!    normals, and the ambient term into the frame.
//! 4. Choose the lights to draw: those not dark, as the lightning is
//!    between flashes, and on screen, each with the screen rectangle its box
//!    covers. Each one the eye isn't near is queried against the G-buffer's
//!    depth, for frames to come, and skipped if an earlier query found its
//!    box hidden.
//! 5. Per light, inside its rectangle: count its volumes into the stencil,
//!    its still ones, z-fail for those the near plane might touch and
//!    z-pass for the rest, then its moving ones. Then shade it through its
//!    box where the count is zero.
//! 6. Add the lights' accumulation into the frame, then the debug views
//!    and the edge overlay over it.

use super::{DebugView, Shadows};
use crate::geometry::hull::ConvexHull;
use crate::lights::PointLight;
use crate::renderer;
use crate::settings;
use crate::volumes::Counting;
use geeb::{CartCtx, wgpu};
use glam::{DVec3, Mat4, Vec2, Vec3};

impl Shadows {
    /// Records the frame into GEEB's encoder.
    pub(super) fn draw_frame(&mut self, ctx: &mut CartCtx<'_>) {
        let framebuffer = ctx.framebuffer();
        let size = framebuffer.texture().size();
        let aspect = f64::from(size.width) / f64::from(size.height);
        let view_proj = self.camera.view_proj(aspect);
        let near_pyramid = self.camera.near_pyramid(aspect);
        let near_bounds = near_pyramid.bounds();
        // The flashlight goes where the camera is now.
        self.lights[self.flashlight.index] = self.flashlight.light(&self.camera).fitted(self.bounds);
        // The balls out of their piles: the held one where the camera is
        // now, and the falling ones.
        let balls = self.loose_balls();
        self.renderer.write_balls(ctx.device(), ctx.queue(), &balls);

        let queue = ctx.queue();
        let mut frame = self.renderer.begin_frame(queue, ctx.encoder(), framebuffer, view_proj, &self.lights);
        frame.build_volumes(&self.lights, self.camera.eye, self.camera.near_corners(aspect));
        frame.gbuffer();

        // The lights that can add anything, each with the screen rectangle
        // its box covers, and its still volumes split by counting.
        let mut shown = Vec::new();
        let mut queries = Vec::new();
        let mut skipped = 0;
        let mut z_fail_count = 0;
        for (index, (light, volumes)) in self.lights.iter().zip(&self.volumes).enumerate() {
            if light.colour == Vec3::ZERO {
                continue;
            }
            // Without its still volumes, a light would shine through walls.
            // The ones that move have none.
            let moves = index == self.moving.index || index == self.flashlight.index;
            if self.still_build.is_some() && !moves {
                continue;
            }
            let Some(scissor) = light_scissor(light, view_proj, size) else {
                continue;
            };
            // Occlusion culling: every on-screen light the eye isn't near
            // is queried, and one whose box was hidden at the last result
            // is skipped.
            if !renderer::eye_near_light(light, self.camera.eye) {
                queries.push(index);
                if self.renderer.light_hidden(index) {
                    skipped += 1;
                    continue;
                }
            }

            // Z-pass counts volume faces in front of the visible surface,
            // which fails when the eye is inside a volume or the near plane
            // cuts one open. Any volume touching the near-plane pyramid
            // could be such a volume, so it uses z-fail, which counts faces
            // behind the surface instead. Both add into the same stencil
            // count.
            let mut z_fail = Vec::new();
            let mut z_pass = Vec::new();
            for (brush, volume) in volumes.iter().enumerate() {
                if let Some(volume) = volume {
                    let batch =
                        if touches(&volume.hull, &near_pyramid, near_bounds) { &mut z_fail } else { &mut z_pass };
                    batch.push(brush);
                }
            }
            z_fail_count += z_fail.len();
            shown.push((index, scissor, z_pass, z_fail));
        }

        frame.query_lights(&queries);
        let tally = &mut self.volume_tally;
        tally.frames += 1;
        for (index, scissor, z_pass, z_fail) in &shown {
            let (z_pass_triangles, z_fail_triangles) = frame.count_volumes(*index, *scissor, z_pass, z_fail);
            tally.z_pass += u64::from(z_pass_triangles);
            tally.z_fail += u64::from(z_fail_triangles);
            match self.view {
                DebugView::Counts => frame.show_count(*scissor),
                DebugView::Off | DebugView::Volumes => {
                    let eye_near = renderer::eye_near_light(&self.lights[*index], self.camera.eye);
                    frame.pile_mask(*index, *scissor);
                    frame.shade(*index, *scissor, eye_near);
                }
            }
        }

        // The debug views and the overlay draw over every light.
        frame.add_accumulation();
        let shown_count = shown.len();
        if self.view == DebugView::Volumes {
            let lights: Vec<usize> = shown.iter().map(|&(index, ..)| index).collect();
            let mut debug_volumes = Vec::new();
            for (index, _, z_pass, z_fail) in shown {
                debug_volumes.push((index, z_pass, Counting::ZPass));
                debug_volumes.push((index, z_fail, Counting::ZFail));
            }
            frame.debug_volumes(&debug_volumes, &lights);
        }
        if settings::get().edges {
            frame.edges();
        }
        frame.finish();
        self.renderer.note_lights(shown_count, skipped);

        if z_fail_count != self.z_fail_count {
            log::debug!("shadows: {z_fail_count} volumes use z-fail");
            self.z_fail_count = z_fail_count;
        }
    }
}

/// Whether `volume` touches the near-plane pyramid, whose bounds are
/// `near_bounds`. The bounds test rejects almost every volume before the
/// separating axis test, whose edge pairs make it the costly part.
fn touches(volume: &ConvexHull, near_pyramid: &ConvexHull, near_bounds: (DVec3, DVec3)) -> bool {
    let (min, max) = volume.bounds();
    let (near_min, near_max) = near_bounds;
    min.cmple(near_max).all() && max.cmpge(near_min).all() && volume.intersects(near_pyramid)
}

/// Screen rectangle covering the light's box, in pixels of a frame of
/// `size`, as `[x, y, width, height]`, or `None` when it is empty. Falls
/// back to the full frame when any corner is behind the camera, where
/// projecting it would be meaningless.
fn light_scissor(light: &PointLight, view_proj: Mat4, size: wgpu::Extent3d) -> Option<[u32; 4]> {
    // A light fitted to nothing lights nothing.
    if light.box_min.cmpgt(light.box_max).any() {
        return None;
    }
    let screen = Vec2::new(size.width as f32, size.height as f32);
    let (lo, hi) = (light.box_min.as_vec3(), light.box_max.as_vec3());
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let clip = view_proj * corner.extend(1.0);
        if clip.w <= 0.0 {
            return Some([0, 0, size.width, size.height]);
        }
        let ndc = Vec2::new(clip.x, clip.y) / clip.w;
        min = min.min(ndc);
        max = max.max(ndc);
    }

    // Normalised device coordinates have Y up; pixel rows count down.
    let to_pixel = |ndc: Vec2| {
        let pixel = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * screen;
        pixel.clamp(Vec2::ZERO, screen)
    };
    let a = to_pixel(min);
    let b = to_pixel(max);
    let (x0, x1) = (a.x.min(b.x).floor() as u32, a.x.max(b.x).ceil() as u32);
    let (y0, y1) = (a.y.min(b.y).floor() as u32, a.y.max(b.y).ceil() as u32);
    if x1 == x0 || y1 == y0 {
        return None;
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}
