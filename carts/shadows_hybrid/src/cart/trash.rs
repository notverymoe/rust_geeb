//! Picking trash balls up and letting them go.
//!
//! The grab control aims along the view: if the nearest thing it meets is a
//! pile, the ball whose surface lies nearest the hit leaves the pile and is
//! held ahead of the view. Grabbing again lets it go, to fall straight down
//! ([`Ball::fall`]). A ball that lands joins the pile it met, or the nearest
//! within that pile's blend radius, or starts a pile of its own. Whichever
//! pile changes is meshed again, and its field baked again next frame.

use std::sync::Arc;

use super::Shadows;
use super::level::PILE_CELL;
use crate::geometry::hull::ConvexHull;
use crate::piles::Pile;
use crate::piles::ball::Ball;
use crate::renderer::{MAX_PILES, PILE_CAPACITY};
use geeb::wgpu;
use glam::DVec3;

/// How far ahead of the eye a held ball's surface is, in metres.
const HOLD_DISTANCE: f64 = 0.8;

/// The height of the floor balls fall onto.
const FLOOR: f64 = 0.0;

/// The blend radius of a pile a ball starts, when there's no pile to take
/// one from.
const DEFAULT_BLEND: f64 = 0.25;

impl Shadows {
    /// Picks up the ball the view aims at, or lets the held one go.
    pub(super) fn grab(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        match self.held.take() {
            Some(radius) => self.falling.push(Ball::new(self.held_centre(radius), radius)),
            None => self.pick_up(device, queue),
        }
    }

    /// The balls out of their piles, as centres and radii: the held one
    /// where the camera is now, then the falling ones.
    pub(super) fn loose_balls(&self) -> Vec<(DVec3, f64)> {
        let held = self.held.map(|radius| (self.held_centre(radius), radius));
        held.into_iter().chain(self.falling.iter().map(|ball| (ball.centre, ball.radius))).collect()
    }

    /// Where the view's centre lands: the nearest hit of the ray along the
    /// view on a brush, a wall or a pile, as the distance, the point, the
    /// surface's normal there, and the pile hit, if it was one.
    fn aim(&self) -> Option<(f64, DVec3, DVec3, Option<usize>)> {
        let (origin, direction) = (self.camera.eye, self.camera.forward());
        let solid = self.brushes.iter().map(Arc::as_ref).chain(&self.walls);
        let solid = solid.filter_map(|hull| raycast_hull(hull, origin, direction));
        let mut best = solid.map(|(t, normal)| (t, normal, None)).min_by(|a, b| a.0.total_cmp(&b.0));
        for (index, pile) in self.piles.iter().enumerate() {
            if let Some(hit) = pile.raycast(origin, direction)
                && best.is_none_or(|(t, ..)| hit.t < t)
            {
                best = Some((hit.t, hit.normal, Some(index)));
            }
        }
        best.map(|(t, normal, pile)| (t, origin + direction * t, normal, pile))
    }

    /// Picks up the trash ball nearest where the view's centre lands on a
    /// pile: the sphere whose surface is nearest there, and the pile
    /// remeshed.
    fn pick_up(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let Some((_, point, _, Some(index))) = self.aim()
            && let Some(sphere) = self.piles[index].remove_nearest(point)
        {
            self.held = Some(sphere.w);
            self.remesh(device, queue, index);
        }
    }

    /// Where a held ball of `radius` is: ahead of the eye, along the view.
    fn held_centre(&self, radius: f64) -> DVec3 {
        self.camera.eye + self.camera.forward() * (HOLD_DISTANCE + radius)
    }

    /// Lets every falling ball fall for `dt` seconds. One that lands joins
    /// the pile it met, or the nearest within that pile's blend radius, or
    /// else starts a pile of its own.
    pub(super) fn advance_balls(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, dt: f64) {
        let mut index = 0;
        while index < self.falling.len() {
            let mut ball = self.falling[index];
            if !ball.fall(dt, FLOOR, &self.piles) {
                self.falling[index] = ball;
                index += 1;
                continue;
            }
            self.falling.swap_remove(index);
            let pile = match ball.pile_to_join(&self.piles, PILE_CAPACITY) {
                Some(pile) => Some(pile),
                None => empty_pile(&mut self.piles),
            };
            let Some(pile) = pile else {
                log::info!("shadows: no pile can take the ball, and no room for another");
                continue;
            };
            self.piles[pile].spheres.push(ball.sphere());
            self.remesh(device, queue, pile);
        }
    }

    /// Remeshes pile `index` and writes it, spheres and mesh.
    fn remesh(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, index: usize) {
        let pile = &mut self.piles[index];
        let mesh = pile.mesh(PILE_CELL);
        log::info!(
            "shadows: pile {index} now {} spheres, {} triangles, mesh within {:.1} mm",
            pile.spheres.len(),
            mesh.len() / 3,
            pile.surface_eps * 1e3,
        );
        self.renderer.write_pile(device, queue, index, pile, &mesh);
    }
}

/// Returns the index of a pile with no balls for one to start: one that's
/// been taken apart, or else a new one. `None` if there are `MAX_PILES`
/// already, all with balls.
fn empty_pile(piles: &mut Vec<Pile>) -> Option<usize> {
    if let Some(empty) = piles.iter().position(|pile| pile.spheres.is_empty()) {
        return Some(empty);
    }
    if piles.len() == MAX_PILES {
        return None;
    }
    let k = piles.first().map_or(DEFAULT_BLEND, |pile| pile.k);
    piles.push(Pile::new(Vec::new(), k));
    Some(piles.len() - 1)
}

/// The ray from `origin` along unit `direction` against the convex `hull`:
/// where it enters, and the face's outward normal there, if it does, ahead
/// of the origin.
fn raycast_hull(hull: &ConvexHull, origin: DVec3, direction: DVec3) -> Option<(f64, DVec3)> {
    let (mut enter, mut leave) = (0.0, f64::INFINITY);
    let mut normal = DVec3::ZERO;
    for face in &hull.faces {
        let plane = face.plane;
        let along = plane.normal.dot(direction);
        let distance = plane.signed_distance(origin);
        if along.abs() < 1e-12 {
            if distance > 0.0 {
                return None;
            }
            continue;
        }
        let t = -distance / along;
        if along < 0.0 {
            if t > enter {
                enter = t;
                normal = plane.normal;
            }
        } else {
            leave = leave.min(t);
        }
        if enter > leave {
            return None;
        }
    }
    // A ray starting inside hits nothing to aim at.
    (normal != DVec3::ZERO).then_some((enter, normal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec4;

    /// Moving a lone ball about any number of times never runs out of piles,
    /// as the one it leaves is used again.
    #[test]
    fn a_pile_taken_apart_is_used_again() {
        let ball = DVec4::new(0.0, 0.0, 0.2, 0.2);
        let mut piles = vec![Pile::new(vec![ball], 0.3), Pile::new(vec![ball], 0.3)];
        for _ in 0..MAX_PILES * 2 {
            let lifted = piles[1].remove_nearest(DVec3::ZERO).expect("the pile has a ball");
            let index = empty_pile(&mut piles).expect("a pile was just emptied");
            piles[index].spheres.push(lifted);
        }
        assert_eq!(piles.len(), 2);
    }

    #[test]
    fn piles_run_out_only_once_all_have_balls() {
        let mut piles = Vec::new();
        for expected in 0..MAX_PILES {
            assert_eq!(empty_pile(&mut piles), Some(expected));
            piles[expected].spheres.push(DVec4::new(0.0, 0.0, 0.2, 0.2));
        }
        assert_eq!(empty_pile(&mut piles), None);
    }
}
