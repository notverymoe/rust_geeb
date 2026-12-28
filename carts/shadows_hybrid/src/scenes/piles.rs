//! The piles scene (`SHADOWS_SCENE=piles`): a room with four trash piles,
//! two side lamps aimed across them, a patrol lamp circling between them,
//! and the flashlight. Piles cast by a test in the light shader, marching
//! each pile's distance field (`piles`, `renderer/deferred.wgsl`); the
//! room's few brushes cast stencil volumes as everywhere else, so both
//! kinds of shadow meet on the floor and on the piles.

use super::movers::Mover;
use crate::camera::FlyCamera;
use crate::geometry::hull::ConvexHull;
use crate::lights::PointLight;
use crate::piles::Pile;
use glam::{DVec3, DVec4, Vec3};

/// The inside of the enclosure, as `(min, max)`: the room, floor at z = 0.
pub(crate) const ENCLOSURE_INSIDE: (DVec3, DVec3) = (DVec3::new(-6.0, -5.0, 0.0), DVec3::new(6.0, 5.0, 5.0));

/// The piles' blend radius, in metres.
const BLEND: f64 = 0.25;

/// Two pillars, a low wall and a crate, for stencil shadows to cross the
/// piles' and fall on them.
pub(crate) fn brushes() -> Vec<ConvexHull> {
    let at = |min: [f64; 3], max: [f64; 3]| ConvexHull::authored_box(DVec3::from(min), DVec3::from(max));
    vec![
        at([-3.25, 0.75, 0.0], [-2.75, 1.25, 5.0]),
        at([2.75, -0.25, 0.0], [3.25, 0.25, 5.0]),
        at([-2.0, -3.4, 0.0], [2.0, -3.1, 1.2]),
        at([0.0, 0.5, 0.0], [0.9, 1.4, 0.9]),
    ]
}

/// The room has no movers.
pub(crate) const fn movers(_first_brush: usize) -> Vec<Mover> {
    Vec::new()
}

/// Four heaps, each a seeded scatter of spheres, bigger and higher towards
/// its middle: 34, 45, 52 and 60 spheres.
pub(crate) fn piles() -> Vec<Pile> {
    let heap = |centre: [f64; 2], spread: f64, count: usize, seed: u32| {
        let mut state = seed;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            f64::from(state) / f64::from(u32::MAX)
        };
        let spheres = (0..count)
            .map(|_| {
                let angle = next() * std::f64::consts::TAU;
                let out = next().sqrt() * spread;
                let radius = 0.18 + 0.22 * next() * (1.0 - out / spread * 0.5);
                let height = (1.0 - out / spread) * spread * 0.55 + radius * 0.4;
                DVec4::new(centre[0] + out * angle.cos(), centre[1] + out * angle.sin(), height, radius)
            })
            .collect();
        Pile::new(spheres, BLEND)
    };
    vec![
        heap([-3.0, -1.2], 1.0, 34, 0x1234_5679),
        heap([1.6, 2.6], 1.3, 45, 0x9e37_79b9),
        heap([3.4, -2.4], 1.2, 52, 0x7f4a_7c15),
        heap([-1.4, 2.8], 1.5, 60, 0x2545_f491),
    ]
}

/// Two lamps low on the side walls, shining across the piles.
pub(crate) fn lights() -> Vec<PointLight> {
    let (lo, hi) = ENCLOSURE_INSIDE;
    vec![
        PointLight {
            position: DVec3::new(-5.6, 0.4, 1.4),
            box_min: lo,
            box_max: hi,
            colour: Vec3::new(2.6, 1.9, 1.2),
            reach: Some(13.0),
        },
        PointLight {
            position: DVec3::new(5.6, -0.6, 1.8),
            box_min: lo,
            box_max: hi,
            colour: Vec3::new(1.1, 1.6, 2.6),
            reach: Some(13.0),
        },
    ]
}

/// Above the ceiling, lighting nothing: the room has no window.
pub(crate) const fn lightning() -> PointLight {
    PointLight {
        position: DVec3::new(0.0, 0.0, 8.0),
        box_min: DVec3::new(-1.0, -1.0, 5.5),
        box_max: DVec3::new(1.0, 1.0, 6.0),
        colour: Vec3::new(40.0, 42.0, 52.0),
        reach: Some(10.0),
    }
}

/// A lamp circling between the piles at knee height, at least 0.6 m from
/// every pile's sheet and 0.3 m from every brush. A lamp in a pile's skin
/// shadows nearly everything it lights by that pile; the loop this replaced
/// grazed one within millimetres.
pub(crate) fn moving_light(phase: f64) -> PointLight {
    let (lo, hi) = ENCLOSURE_INSIDE;
    PointLight {
        position: DVec3::new(0.4 + 2.0 * phase.cos(), -0.4 + 0.6 * phase.sin(), 0.7),
        box_min: lo,
        box_max: hi,
        colour: Vec3::new(2.2, 2.0, 1.6),
        reach: Some(7.0),
    }
}

/// Six slabs around `ENCLOSURE_INSIDE`, as the room has
/// ([`room::enclosure`](super::room::enclosure)).
pub(crate) fn enclosure() -> Vec<ConvexHull> {
    let (lo, hi) = ENCLOSURE_INSIDE;
    let t = 1.0;
    vec![
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, lo.z - t), DVec3::new(hi.x + t, hi.y + t, lo.z)),
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, hi.z), DVec3::new(hi.x + t, hi.y + t, hi.z + t)),
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, lo.z), DVec3::new(lo.x, hi.y + t, hi.z)),
        ConvexHull::authored_box(DVec3::new(hi.x, lo.y - t, lo.z), DVec3::new(hi.x + t, hi.y + t, hi.z)),
        ConvexHull::authored_box(DVec3::new(lo.x, lo.y - t, lo.z), DVec3::new(hi.x, lo.y, hi.z)),
        ConvexHull::authored_box(DVec3::new(lo.x, hi.y, lo.z), DVec3::new(hi.x, hi.y + t, hi.z)),
    ]
}

/// Places to jump the camera to. The first is where the camera starts.
pub(crate) fn viewpoints() -> Vec<(&'static str, FlyCamera)> {
    let at = |eye: [f64; 3], target: [f64; 3], fov: f64| {
        FlyCamera::looking_at(DVec3::from(eye), DVec3::from(target), fov.to_radians())
    };
    vec![
        // The whole room from a high corner.
        ("overview", at([-5.5, -4.5, 4.2], [0.5, 0.5, 0.3], 70.0)),
        // Low across the piles, into both lamps' light.
        ("across", at([0.2, -2.6, 1.5], [0.0, 2.4, 0.4], 70.0)),
        // Close on the biggest pile's flank: blend fillets and creases.
        ("close", at([-0.4, 1.2, 1.1], [-1.4, 2.8, 0.5], 60.0)),
        // Down onto the floor between piles, where their shadows fall.
        ("floor", at([0.6, -1.6, 3.4], [0.4, 0.4, 0.0], 65.0)),
    ]
}
