//! The mall: a scene of many lamps, chosen with `SHADOWS_SCENE=mall`.
//!
//! An abandoned shopping mall's central hall: four storeys, a void down the
//! middle under an open skylight frame, and walkways on both sides in front
//! of six shops a storey. Every shop has an empty display, with no glass,
//! and a lamp behind it, so 48 lamps throw light out through the displays,
//! onto the walkways, down into the void and across the hall. The railings
//! along the walkways give hundreds of thin casters. The lightning flashes
//! down through the skylight frame, and the moving light is a patrol lamp
//! walking the ground floor.
//!
//! World space is the room's: right-handed, Z-up, the ground floor at
//! z = 0. The hall runs along +X from x = 0 to `LENGTH`, centred on y = 0.

use crate::camera::FlyCamera;
use crate::geometry::hull::{ConvexHull, Plane};
use crate::lights::PointLight;
use crate::scenes::movers::Mover;
use glam::{DMat3, DVec3, Vec3};

/// The hall's length, along X.
const LENGTH: f64 = 60.0;

/// Shops a side a storey, and how wide each is.
const SHOPS: usize = 6;
const SHOP_WIDTH: f64 = LENGTH / SHOPS as f64;

/// Storeys, the ground floor included, and their height, floor to floor.
const STOREYS: usize = 4;
const STOREY: f64 = 4.5;

/// How thick a floor is: each upper floor's slab hangs below its level.
const SLAB: f64 = 0.4;

/// Where the roof starts.
const ROOF: f64 = STOREYS as f64 * STOREY;

/// Half the void's width: the walkways' edges.
const VOID: f64 = 4.0;

/// Where the shopfronts start, and how thick they are.
const FRONT: f64 = 7.5;
const FRONT_DEPTH: f64 = 0.4;

/// Where the shops' back walls start, and how thick walls are.
const BACK: f64 = 14.0;
const WALL: f64 = 0.5;

/// A display's sill and lintel, above its storey's floor.
const SILL: f64 = 0.7;
const LINTEL: f64 = 3.2;

/// The floor of storey `k`, counted from the ground floor's 0.
fn level(k: usize) -> f64 {
    k as f64 * STOREY
}

/// The ceiling of storey `k`: the underside of the next floor's slab, or
/// the roof.
fn ceiling(k: usize) -> f64 {
    if k + 1 == STOREYS { ROOF } else { level(k + 1) - SLAB }
}

/// An authored box on one side of the hall: `side` is 1 for +Y, -1 for -Y,
/// and the box is given as on the +Y side, mirrored for the other.
fn side_box(side: f64, min: DVec3, max: DVec3) -> ConvexHull {
    if side > 0.0 {
        ConvexHull::authored_box(min, max)
    } else {
        ConvexHull::authored_box(DVec3::new(min.x, -max.y, min.z), DVec3::new(max.x, -min.y, max.z))
    }
}

const SIDES: [f64; 2] = [1.0, -1.0];

/// Every brush that casts.
pub(crate) fn brushes() -> Vec<ConvexHull> {
    let mut brushes = vec![
        // The ground floor, under everything.
        ConvexHull::authored_box(DVec3::new(0.0, -BACK - WALL, -0.5), DVec3::new(LENGTH, BACK + WALL, 0.0)),
        // The hall's two end walls, full height.
        ConvexHull::authored_box(DVec3::new(-WALL, -BACK - WALL, -0.5), DVec3::new(0.0, BACK + WALL, ROOF + WALL)),
        ConvexHull::authored_box(
            DVec3::new(LENGTH, -BACK - WALL, -0.5),
            DVec3::new(LENGTH + WALL, BACK + WALL, ROOF + WALL),
        ),
    ];

    for side in SIDES {
        // The shops' back wall, and the roof over the shops and walkway.
        brushes.push(side_box(side, DVec3::new(0.0, BACK, 0.0), DVec3::new(LENGTH, BACK + WALL, ROOF)));
        brushes.push(side_box(side, DVec3::new(0.0, VOID, ROOF), DVec3::new(LENGTH, BACK + WALL, ROOF + WALL)));
        for k in 0..STOREYS {
            brushes.extend(storey(side, k));
        }
    }

    // The skylight frame over the void: open, every beam a thin caster
    // under the lightning.
    let beams = (LENGTH / 3.0) as usize;
    for i in 0..beams {
        let x = 1.5 + 3.0 * i as f64;
        brushes.push(ConvexHull::authored_box(DVec3::new(x - 0.1, -VOID, ROOF), DVec3::new(x + 0.1, VOID, ROOF + 0.4)));
    }

    // On the ground floor of the void: a fountain, and planters along the
    // hall.
    brushes.push(fountain(DVec3::new(LENGTH / 2.0, 0.0, 0.0), 2.0, 0.6));
    for x in [10.0, 20.0, 40.0, 50.0] {
        brushes.push(ConvexHull::authored_box(DVec3::new(x - 0.6, -0.6, 0.0), DVec3::new(x + 0.6, 0.6, 0.8)));
    }
    brushes
}

/// One storey on one side: its floor and railing above the ground floor,
/// its columns, and its shopfronts and partitions.
fn storey(side: f64, k: usize) -> Vec<ConvexHull> {
    let (floor, top) = (level(k), ceiling(k));
    let mut brushes = Vec::new();

    if k > 0 {
        // The floor of the walkway and the shops behind it.
        brushes.push(side_box(side, DVec3::new(0.0, VOID, floor - SLAB), DVec3::new(LENGTH, BACK, floor)));
        // The railing along the walkway's edge: a top rail, and a baluster
        // every metre under it.
        brushes.push(side_box(side, DVec3::new(0.0, VOID, floor + 1.0), DVec3::new(LENGTH, VOID + 0.12, floor + 1.08)));
        for i in 0..LENGTH as usize {
            let x = 0.5 + i as f64;
            brushes.push(side_box(
                side,
                DVec3::new(x - 0.04, VOID + 0.02, floor),
                DVec3::new(x + 0.04, VOID + 0.1, floor + 1.0),
            ));
        }
    }

    // Columns behind the railing, in the middle of every shop's frontage.
    for j in 0..SHOPS {
        let x = (j as f64 + 0.5) * SHOP_WIDTH;
        brushes.push(side_box(side, DVec3::new(x - 0.3, VOID + 0.5, floor), DVec3::new(x + 0.3, VOID + 1.1, top)));
    }

    // Shopfronts: a pillar at every boundary between shops, and in each
    // shop an empty display between a bulkhead and a header, split by a
    // mullion.
    let (front, behind) = (FRONT, FRONT + FRONT_DEPTH);
    for j in 0..=SHOPS {
        let x = j as f64 * SHOP_WIDTH;
        let (x0, x1) = ((x - 0.3).max(0.0), (x + 0.3).min(LENGTH));
        brushes.push(side_box(side, DVec3::new(x0, front, floor), DVec3::new(x1, behind, top)));
    }
    for j in 0..SHOPS {
        let (x0, x1) = (j as f64 * SHOP_WIDTH + 0.3, (j + 1) as f64 * SHOP_WIDTH - 0.3);
        let middle = f64::midpoint(x0, x1);
        brushes.push(side_box(side, DVec3::new(x0, front, floor), DVec3::new(x1, behind, floor + SILL)));
        brushes.push(side_box(side, DVec3::new(x0, front, floor + LINTEL), DVec3::new(x1, behind, top)));
        brushes.push(side_box(
            side,
            DVec3::new(middle - 0.06, front, floor + SILL),
            DVec3::new(middle + 0.06, behind, floor + LINTEL),
        ));
    }

    // Partitions between the shops.
    for j in 1..SHOPS {
        let x = j as f64 * SHOP_WIDTH;
        brushes.push(side_box(side, DVec3::new(x - 0.15, behind, floor), DVec3::new(x + 0.15, BACK, top)));
    }
    brushes
}

/// An octagonal basin standing on the floor at `centre`, `apothem` from
/// its centre to each side, `height` tall: turned faces, as the room's
/// pillar has.
fn fountain(centre: DVec3, apothem: f64, height: f64) -> ConvexHull {
    let mut planes: Vec<Plane> = (0..8)
        .map(|i| {
            let normal = DMat3::from_rotation_z(f64::from(i) * std::f64::consts::FRAC_PI_4) * DVec3::X;
            Plane::new(normal, centre + normal * apothem)
        })
        .collect();
    planes.push(Plane::new(DVec3::Z, centre + DVec3::Z * height));
    planes.push(Plane::new(DVec3::NEG_Z, centre));
    ConvexHull::authored(&planes).expect("fountain")
}

/// The mall has no movers.
pub(crate) const fn movers(_first_brush: usize) -> Vec<Mover> {
    Vec::new()
}

/// The shop lamps' colours, cycled through, so neighbouring shops differ:
/// warm, cool, neon magenta, green, amber and white.
const COLOURS: [Vec3; 6] = [
    Vec3::new(2.6, 1.9, 1.2),
    Vec3::new(1.1, 1.6, 2.6),
    Vec3::new(2.4, 0.8, 2.0),
    Vec3::new(1.0, 2.4, 1.2),
    Vec3::new(2.8, 1.6, 0.6),
    Vec3::new(2.2, 2.2, 2.2),
];

/// One lamp a shop, under its ceiling, in the middle of the shop.
///
/// A lamp's box holds its shop, the walkway in front, and the hall across
/// to the opposite shopfronts, from the ground floor up to its own ceiling:
/// its light leaves through the display, which is below it, so it can only
/// shine down and across.
pub(crate) fn lights() -> Vec<PointLight> {
    let mut lights = Vec::new();
    for k in 0..STOREYS {
        for (s, side) in SIDES.into_iter().enumerate() {
            for j in 0..SHOPS {
                let (x0, x1) = (j as f64 * SHOP_WIDTH, (j + 1) as f64 * SHOP_WIDTH);
                let y = side * (FRONT + BACK) / 2.0;
                let (near, far) = (side * -FRONT - side * 0.5, side * BACK);
                lights.push(PointLight {
                    position: DVec3::new(f64::midpoint(x0, x1), y, ceiling(k) - 0.5),
                    box_min: DVec3::new((x0 - 6.0).max(0.0), near.min(far), -0.5),
                    box_max: DVec3::new((x1 + 6.0).min(LENGTH), near.max(far), ceiling(k)),
                    colour: COLOURS[(k * 5 + s * 3 + j) % COLOURS.len()],
                    reach: Some(14.0),
                });
            }
        }
    }
    lights
}

/// The lightning, above the skylight, flashing down into the void.
pub(crate) const fn lightning() -> PointLight {
    PointLight {
        position: DVec3::new(LENGTH / 2.0, 0.0, ROOF + 8.0),
        box_min: DVec3::new(0.0, -BACK, -0.5),
        box_max: DVec3::new(LENGTH, BACK, ROOF + 9.0),
        colour: Vec3::new(40.0, 42.0, 52.0),
        reach: Some(45.0),
    }
}

/// The patrol lamp at `phase` radians along its beat: up and down the
/// ground floor of the void, swaying across it, at hand height, above the
/// fountain and the planters.
pub(crate) fn moving_light(phase: f64) -> PointLight {
    PointLight {
        position: DVec3::new(LENGTH / 2.0 + 26.0 * phase.sin(), 2.5 * (phase * 3.0).cos(), 1.6),
        box_min: DVec3::new(0.0, -BACK, -0.5),
        box_max: DVec3::new(LENGTH, BACK, ROOF),
        colour: Vec3::new(3.0, 2.7, 2.2),
        reach: Some(9.0),
    }
}

/// The inside of the enclosure (`enclosure`), as `(min, max)`: the mall,
/// and the lightning above its roof.
pub(crate) const ENCLOSURE_INSIDE: (DVec3, DVec3) = (DVec3::new(-2.0, -16.0, -2.0), DVec3::new(62.0, 16.0, 30.0));

/// Six slabs around `ENCLOSURE_INSIDE`, as the room has
/// ([`room::enclosure`](super::room::enclosure)). Here they're only seen through
/// the skylight, as the sky.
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
    let walkway = level(2) + 1.7;
    let top = level(3) + 1.8;
    vec![
        // The whole hall from its top end, over the void.
        ("hall", at([1.5, 0.0, 16.0], [45.0, 0.0, 3.0], 65.0)),
        // The ground floor, looking down the hall and up at the walkways.
        ("ground floor", at([4.0, -2.0, 1.7], [50.0, 1.5, 7.0], 70.0)),
        // Along the second floor's walkway, between the railing's shadows
        // and the lit displays.
        ("walkway", at([2.0, 6.0, walkway], [40.0, 6.0, level(2) + 0.5], 65.0)),
        // Down over the top floor's railing, into the void.
        ("over the railing", at([22.0, 5.8, top], [30.0, 0.0, 0.0], 60.0)),
        // Inside a first-floor shop, looking out through its display.
        ("in a shop", at([25.0, 12.8, level(1) + 1.8], [25.0, -2.0, level(1) + 1.0], 70.0)),
        // Up through the void at the skylight frame. Strike lightning.
        ("skylight", at([30.5, 0.5, 2.0], [30.0, 1.0, ROOF], 75.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patrol() -> impl Iterator<Item = PointLight> {
        (0..2000).map(|i| moving_light(f64::from(i) * std::f64::consts::TAU / 2000.0))
    }

    /// Many lamps and many casters: that's what the scene is for.
    #[test]
    fn there_are_many_lamps_and_casters() {
        assert_eq!(lights().len(), STOREYS * 2 * SHOPS);
        assert!(brushes().len() > 600, "{} brushes", brushes().len());
    }

    /// No light is in or touching a brush, where that brush would stop
    /// casting, and every lamp is in its own box.
    #[test]
    fn lights_stay_clear() {
        let brushes = brushes();
        let fixed = lights().into_iter().chain([lightning()]).map(|light| (light, 0.1));
        for (light, margin) in fixed.chain(patrol().map(|light| (light, 0.1))) {
            assert!(light.position.cmpgt(light.box_min).all() && light.position.cmplt(light.box_max).all());
            for brush in &brushes {
                let outside = brush.faces.iter().any(|face| face.plane.signed_distance(light.position) > margin);
                assert!(outside, "the light at {} is in or touching a brush", light.position);
            }
        }
    }

    /// Every brush, light and viewpoint lies inside the enclosure, which
    /// casts no shadows; and no viewpoint is inside a brush.
    #[test]
    fn everything_is_enclosed() {
        let (lo, hi) = ENCLOSURE_INSIDE;
        let inside = |p: DVec3| p.cmpgt(lo).all() && p.cmplt(hi).all();
        let brushes = brushes();
        for brush in &brushes {
            let (min, max) = brush.bounds();
            assert!(inside(min) && inside(max), "a brush reaches {min} to {max}");
        }
        for light in lights().into_iter().chain([lightning()]).chain(patrol()) {
            assert!(inside(light.position), "a light at {}", light.position);
        }
        for (name, camera) in viewpoints() {
            assert!(inside(camera.eye), "the {name} viewpoint");
            let in_brush = brushes.iter().any(|b| b.faces.iter().all(|f| f.plane.signed_distance(camera.eye) < 0.1));
            assert!(!in_brush, "the {name} viewpoint is in a brush");
        }
    }
}
