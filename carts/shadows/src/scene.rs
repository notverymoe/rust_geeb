//! The test scene: brushes, lights and viewpoints. Each piece exists to
//! show one behaviour of the shadow algorithm; the comments say which.
//!
//! World space is right-handed and Z-up, like TrenchBroom and Blender, so
//! map coordinates need only a scale, never a rotation. The floor is the
//! XY plane at z = 0.

use crate::camera::FlyCamera;
use crate::hull::{ConvexHull, Plane};
use crate::mall;
use crate::movers::Mover;
use crate::shadow::PointLight;
use glam::{DMat3, DVec3, Vec3};

/// Which scene a run shows, from `SHADOWS_SCENE`: `room`, the default, the
/// test scene this module builds, or `mall`, many lamps (`mall.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scene {
    Room,
    Mall,
}

/// The scene this run shows, read from `SHADOWS_SCENE` the first time.
pub(crate) fn active() -> Scene {
    static ACTIVE: std::sync::OnceLock<Scene> = std::sync::OnceLock::new();
    *ACTIVE.get_or_init(|| match std::env::var("SHADOWS_SCENE").as_deref() {
        Ok("mall") => Scene::Mall,
        Ok("room") | Err(_) => Scene::Room,
        Ok(other) => {
            log::warn!("shadows: no scene {other:?}; use room or mall");
            Scene::Room
        }
    })
}

impl Scene {
    pub(crate) fn viewpoints(self) -> Vec<(&'static str, FlyCamera)> {
        match self {
            Self::Room => viewpoints(),
            Self::Mall => mall::viewpoints(),
        }
    }

    pub(crate) fn brushes(self) -> Vec<ConvexHull> {
        match self {
            Self::Room => brushes(),
            Self::Mall => mall::brushes(),
        }
    }

    pub(crate) fn movers(self, first_brush: usize) -> Vec<Mover> {
        match self {
            Self::Room => movers(first_brush),
            Self::Mall => mall::movers(first_brush),
        }
    }

    pub(crate) fn enclosure(self) -> Vec<ConvexHull> {
        match self {
            Self::Room => enclosure(),
            Self::Mall => mall::enclosure(),
        }
    }

    pub(crate) fn lights(self) -> Vec<PointLight> {
        match self {
            Self::Room => lights(),
            Self::Mall => mall::lights(),
        }
    }

    pub(crate) const fn lightning(self) -> PointLight {
        match self {
            Self::Room => lightning(),
            Self::Mall => mall::lightning(),
        }
    }

    pub(crate) fn moving_light(self, phase: f64) -> PointLight {
        match self {
            Self::Room => moving_light(phase),
            Self::Mall => mall::moving_light(phase),
        }
    }
}

/// Places to jump the camera to, each set up to show one behaviour. The
/// first is where the camera starts.
pub(crate) fn viewpoints() -> Vec<(&'static str, FlyCamera)> {
    vec![
        // Overview of the main room.
        (
            "overview",
            FlyCamera::looking_at(DVec3::new(-9.0, -13.0, 7.0), DVec3::new(0.0, 0.0, 1.0), 55_f64.to_radians()),
        ),
        // Standing in the tall box's shadow from the warm light: the
        // volumes around the eye must switch to z-fail.
        (
            "in shadow",
            FlyCamera::looking_at(DVec3::new(-4.5, 3.0, 1.5), DVec3::new(3.0, -3.0, 0.5), 70_f64.to_radians()),
        ),
        // Under the canopy, looking at the fixture and the two cubes.
        (
            "fixture",
            FlyCamera::looking_at(DVec3::new(1.5, -11.0, 2.2), DVec3::new(7.5, -5.0, 2.0), 65_f64.to_radians()),
        ),
        // Looks down past the canopy edge at the part of the column above
        // the fixture plane, which the fixture must not light.
        (
            "above the fixture",
            FlyCamera::looking_at(DVec3::new(15.0, -13.0, 8.5), DVec3::new(10.0, -6.0, 4.5), 60_f64.to_radians()),
        ),
        // The brick wall's lit face, at an angle. T-junction cracks show
        // as dark specks along the row boundaries.
        (
            "brick wall",
            FlyCamera::looking_at(DVec3::new(22.0, -6.5, 3.8), DVec3::new(16.0, 0.0, 2.0), 40_f64.to_radians()),
        ),
        // Past the wall's end, onto the plate it shadows. Many bricks'
        // volumes meet here; the shadow should be clean.
        (
            "wall's shadow",
            FlyCamera::looking_at(DVec3::new(22.5, -1.0, 6.5), DVec3::new(17.0, 1.4, 2.5), 45_f64.to_radians()),
        ),
        // The barred window and the floor before it, where a flash throws
        // the bars' shadows. Strike with Tab and F.
        ("window", FlyCamera::looking_at(DVec3::new(-1.0, -3.0, 4.5), DVec3::new(0.0, 9.0, 1.5), 65_f64.to_radians())),
        // The door, and the floor east of it, where the corridor light comes
        // through the doorway. Closed, the door's shadow and the north
        // jamb's meet on the line y = 1 across this floor.
        ("door", FlyCamera::looking_at(DVec3::new(-4.0, -1.5, 4.5), DVec3::new(-7.5, 1.0, 0.0), 65_f64.to_radians())),
        // The lift, from outside the room, rising to sit flush with the
        // canopy.
        ("lift", FlyCamera::looking_at(DVec3::new(1.0, -15.0, 3.0), DVec3::new(6.0, -9.0, 3.0), 60_f64.to_radians())),
        // Behind the flush slabs, close, looking down at the floor where
        // their shadows meet. A lit crack along the seam's line would start
        // at the slabs' back faces.
        ("seam", FlyCamera::looking_at(DVec3::new(1.0, -8.2, 2.2), DVec3::new(-0.5, -10.0, 0.0), 50_f64.to_radians())),
    ]
}

/// Every brush is authored as a plane set, as a TrenchBroom map would give.
pub(crate) fn brushes() -> Vec<ConvexHull> {
    let mut brushes = vec![
        // Floor.
        ConvexHull::authored_box(DVec3::new(-12.0, -12.0, -0.5), DVec3::new(12.0, 12.0, 0.0)),
        // A tall box and a low one.
        ConvexHull::authored_box(DVec3::new(-3.0, 0.0, 0.0), DVec3::new(-2.0, 1.0, 4.0)),
        ConvexHull::authored_box(DVec3::new(2.0, -3.0, 0.0), DVec3::new(4.0, -1.0, 1.5)),
    ];

    // An octagonal pillar: eight side planes plus top and bottom.
    let centre = DVec3::new(1.0, 4.0, 0.0);
    let mut planes: Vec<Plane> = (0..8)
        .map(|i| {
            let angle = i as f64 * std::f64::consts::TAU / 8.0;
            let normal = DVec3::new(angle.cos(), angle.sin(), 0.0);
            Plane::new(normal, centre + normal * 0.8)
        })
        .collect();
    planes.push(Plane::new(DVec3::Z, centre + DVec3::Z * 5.0));
    planes.push(Plane::new(DVec3::NEG_Z, centre));
    brushes.push(ConvexHull::authored(&planes).expect("pillar"));

    // The back wall, with a barred window the lightning shines through.
    brushes.extend(barred_window());

    // A partition across the room's west end, with a doorway for the door
    // (`movers`): two wall pieces either side of it and a lintel over it.
    let (x0, x1) = PARTITION_X;
    brushes.extend([
        ConvexHull::authored_box(DVec3::new(x0, -9.0, 0.0), DVec3::new(x1, -1.0, 4.0)),
        ConvexHull::authored_box(DVec3::new(x0, 1.0, 0.0), DVec3::new(x1, 9.0, 4.0)),
        ConvexHull::authored_box(DVec3::new(x0, -1.0, 3.0), DVec3::new(x1, 1.0, 4.0)),
    ]);

    // A wedge (a ramp) turned off-axis, to show nothing depends on
    // alignment. Its thin end touches the floor: its shadow must reach the
    // very tip, which is why the front cap is not inset.
    let rotation = DMat3::from_rotation_z(0.6);
    let origin = DVec3::new(-5.0, -4.0, 0.0);
    let wedge = [
        Plane::new(rotation * DVec3::new(0.0, -1.0, 1.0), origin + rotation * DVec3::new(0.0, -1.5, 0.0)),
        Plane::new(rotation * DVec3::Y, origin + rotation * DVec3::new(0.0, 1.5, 0.0)),
        Plane::new(DVec3::NEG_Z, origin),
        Plane::new(rotation * DVec3::X, origin + rotation * DVec3::new(1.5, 0.0, 0.0)),
        Plane::new(rotation * DVec3::NEG_X, origin + rotation * DVec3::new(-1.5, 0.0, 0.0)),
    ];
    brushes.push(ConvexHull::authored(&wedge).expect("wedge"));

    // A low canopy with a fixture light mounted 2 mm under it.
    brushes.push(ConvexHull::authored_box(DVec3::new(4.0, -10.0, 4.5), DVec3::new(11.0, -2.0, 5.0)));

    // A tall column just past the canopy's edge. The fixture under the
    // canopy must not light the part above it.
    brushes.push(ConvexHull::authored_box(DVec3::new(11.3, -7.0, 0.0), DVec3::new(11.9, -6.0, 6.0)));

    // Two interpenetrating cubes: one axis-aligned, one turned 45 degrees
    // and raised so each pokes through the other. Their volumes overlap,
    // which stencil counting handles with no special case.
    brushes.push(ConvexHull::authored_box(DVec3::new(5.5, -6.0, 0.0), DVec3::new(7.0, -4.5, 1.5)));
    let turn = DMat3::from_rotation_z(std::f64::consts::FRAC_PI_4);
    let centre = DVec3::new(7.0, -6.2, 1.4);
    let half = 0.75;
    let mut cube: Vec<Plane> = [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y]
        .into_iter()
        .map(|n| Plane::new(turn * n, centre + turn * n * half))
        .collect();
    cube.push(Plane::new(DVec3::Z, centre + DVec3::Z * half));
    cube.push(Plane::new(DVec3::NEG_Z, centre - DVec3::Z * half));
    brushes.push(ConvexHull::authored(&cube).expect("turned cube"));

    // Off the floor's edge, over the void: a brick wall whose rows split at
    // different x positions, and a plate behind it to receive its shadow.
    // Every row boundary is full of T-junctions: a brick's long edge has
    // its neighbours' corners lying on it, but not as its own vertices.
    brushes.extend(brick_wall());
    brushes.push(ConvexHull::authored_box(DVec3::new(12.5, 1.2, -1.0), DVec3::new(23.0, 1.6, 7.0)));

    // Two thin slabs standing flush, with a light exactly in the plane
    // between them (`lights`): the side tilt's weak spot. Their volumes
    // overlap by the tilt times the distance past the shared edge, so on
    // the floor just behind the slabs, the overlap is only as wide as the
    // slabs are thick times the tilt. A crack would show there first. They
    // differ in height, as the door and its jamb do, so their side faces on
    // the shared plane differ too, and a pixel on it is a true tie.
    let ((x0, seam, x1), (y0, y1)) = (SLABS_X, SLABS_Y);
    brushes.extend([
        ConvexHull::authored_box(DVec3::new(x0, y0, 0.0), DVec3::new(seam, y1, 1.0)),
        ConvexHull::authored_box(DVec3::new(seam, y0, 0.0), DVec3::new(x1, y1, 1.25)),
    ]);
    brushes
}

/// Where the flush slabs stand: west edge, seam and east edge, then their
/// front and back faces, 3 cm apart.
const SLABS_X: (f64, f64, f64) = (-1.5, -0.5, 0.5);
const SLABS_Y: (f64, f64) = (-10.5, -10.46875);

/// The back wall, built around a window in four pieces, and the window's
/// bars. The bars are thin casters: 6 cm thick, about a pixel or two from
/// across the room, so their shadows test how volumes hold up when the
/// caster is barely wider than the depth bias.
///
/// The horizontal bar passes through the vertical ones, so their volumes
/// overlap where they cross, and every bar's ends sit flush on the wall.
fn barred_window() -> Vec<ConvexHull> {
    let (y0, y1) = (11.0, 12.0);
    let (sill, lintel) = (2.5, 5.5);
    let mut pieces = vec![
        // Left and right of the window, full height.
        ConvexHull::authored_box(DVec3::new(-12.0, y0, 0.0), DVec3::new(-2.0, y1, 8.0)),
        ConvexHull::authored_box(DVec3::new(2.0, y0, 0.0), DVec3::new(12.0, y1, 8.0)),
        // Below and above it.
        ConvexHull::authored_box(DVec3::new(-2.0, y0, 0.0), DVec3::new(2.0, y1, sill)),
        ConvexHull::authored_box(DVec3::new(-2.0, y0, lintel), DVec3::new(2.0, y1, 8.0)),
    ];

    let half = BAR_THICKNESS / 2.0;
    let middle = f64::midpoint(y0, y1);
    for i in -3..=3 {
        let x = f64::from(i) * 0.5;
        pieces.push(ConvexHull::authored_box(
            DVec3::new(x - half, middle - half, sill),
            DVec3::new(x + half, middle + half, lintel),
        ));
    }
    let z = 4.0;
    pieces.push(ConvexHull::authored_box(
        DVec3::new(-2.0, middle - half, z - half),
        DVec3::new(2.0, middle + half, z + half),
    ));
    pieces
}

/// How thick the window's bars are, across and through the wall.
const BAR_THICKNESS: f64 = 0.06;

/// Where the partition wall and its door stand, from west to east.
const PARTITION_X: (f64, f64) = (-8.3, -8.0);

/// The inside of the enclosure (`enclosure`), as `(min, max)`: room for
/// every brush, every mover's travel, every light, the lightning behind the
/// back wall included, and every viewpoint, the lift's outside the room
/// included. A test checks that they all stay inside.
pub(crate) const ENCLOSURE_INSIDE: (DVec3, DVec3) = (DVec3::new(-15.0, -19.0, -3.0), DVec3::new(28.0, 23.0, 12.0));

/// Six slabs closing the scene in, ceiling and floor included, around
/// `ENCLOSURE_INSIDE`: surfaces to receive light, never to cast.
///
/// Without them most of the screen is void, cleared to infinite depth.
/// A shadow volume's fragments over the void have nothing in front of them
/// to fail the depth test against, so none are rejected early and every one
/// writes stencil. That made the measurements a test of how far volumes
/// spill into empty space, which an enclosed level never shows. The walls
/// give every pixel a surface.
///
/// They cast no shadows. Every light is inside them, so their shadows would
/// fall outside, where nothing is lit; casting would only cost each light a
/// cap the size of the walls.
pub(crate) fn enclosure() -> Vec<ConvexHull> {
    let (lo, hi) = ENCLOSURE_INSIDE;
    let t = 1.0;
    vec![
        // Floor and ceiling, spanning the walls' thickness.
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, lo.z - t), DVec3::new(hi.x + t, hi.y + t, lo.z)),
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, hi.z), DVec3::new(hi.x + t, hi.y + t, hi.z + t)),
        // West and east, spanning the south and north walls' thickness.
        ConvexHull::authored_box(DVec3::new(lo.x - t, lo.y - t, lo.z), DVec3::new(lo.x, hi.y + t, hi.z)),
        ConvexHull::authored_box(DVec3::new(hi.x, lo.y - t, lo.z), DVec3::new(hi.x + t, hi.y + t, hi.z)),
        // South and north, between the west and east walls.
        ConvexHull::authored_box(DVec3::new(lo.x, lo.y - t, lo.z), DVec3::new(hi.x, lo.y, hi.z)),
        ConvexHull::authored_box(DVec3::new(lo.x, hi.y, lo.z), DVec3::new(hi.x, hi.y + t, hi.z)),
    ]
}

/// The movers, whose brushes follow the static ones from `first_brush` on.
pub(crate) fn movers(first_brush: usize) -> Vec<Mover> {
    let (x0, x1) = PARTITION_X;
    vec![
        // A pocket door, exactly as thick as the partition, sliding into the
        // wall north of the doorway. Closed, it fills the doorway flush.
        // The corridor light sits exactly in the plane where the door's
        // north face meets the jamb, so neither face is lit, and both
        // volumes have a side plane through the same edge: the door's ends
        // on that plane, and the jamb's starts on it. A receiver point on
        // the plane is a depth tie for both, across the floor east of the
        // partition, which the side planes' tilt turns into an overlap.
        Mover::new(
            first_brush,
            (DVec3::new(x0, -1.0, 0.0), DVec3::new(x1, 1.0, 3.0)),
            DVec3::new(0.0, 2.0, 0.0),
            1.5,
            2.0,
        ),
        // A lift beside the canopy, rising from the floor until it sits
        // flush with it. At the top its underside is level with the
        // canopy's, 2 mm over the fixture light: the hugged-face case, on a
        // mover.
        Mover::new(
            first_brush + 1,
            (DVec3::new(4.0, -12.0, 0.0), DVec3::new(6.0, -10.0, 0.5)),
            DVec3::new(0.0, 0.0, 4.5),
            3.0,
            2.0,
        ),
    ]
}

/// Rows of bricks with uneven widths and staggered offsets, so no two rows
/// share split points.
fn brick_wall() -> Vec<ConvexHull> {
    let widths = [1.1, 0.7, 1.6, 0.9, 1.3];
    let (x_min, x_max) = (13.0, 19.0);
    let row_height = 0.5;
    let mut bricks = Vec::new();
    for row in 0..8 {
        let z = row as f64 * row_height;
        let mut x = x_min;
        let mut k = row;
        // Shorten the first brick of each row by a different amount.
        let mut width = widths[k % widths.len()] * (0.3 + 0.17 * row as f64);
        while x < x_max {
            let end = (x + width).min(x_max);
            bricks.push(ConvexHull::authored_box(DVec3::new(x, -0.4, z), DVec3::new(end, 0.0, z + row_height)));
            x = end;
            k += 1;
            width = widths[k % widths.len()];
        }
    }
    bricks
}

/// The moving light at `phase` radians along its path.
///
/// Its box holds the whole scene, and is cut only to the light's reach, so
/// nearly every brush casts into it and is rebuilt each time it moves: the
/// worst case. It circles under
/// the canopy and around the cubes, close enough to the wall to light the
/// bricks, bobbing between z = 2.5 and 4. The path is clear of every brush:
/// above the cubes and the low box, below the canopy, and around the column,
/// which stands half a unit inside the circle.
pub(crate) fn moving_light(phase: f64) -> PointLight {
    let centre = DVec3::new(8.0, -5.0, 3.25);
    let radius = 5.0;
    let bob = 0.75 * (phase * 2.3).sin();
    PointLight {
        position: centre + DVec3::new(radius * phase.cos(), radius * phase.sin(), bob),
        box_min: DVec3::new(-12.5, -16.0, -1.5),
        box_max: DVec3::new(30.0, 12.5, 10.0),
        colour: Vec3::new(1.6, 1.4, 1.8),
        reach: None,
    }
}

/// The lightning at the peak of a flash: a distant, very bright light
/// outside the back wall, above the window, so it only reaches the room
/// through the bars.
///
/// Its box covers the room and the space behind the wall, and its reach is
/// set well past the box, so that it still lights the far side of the room.
pub(crate) const fn lightning() -> PointLight {
    PointLight {
        position: DVec3::new(1.0, 20.0, 7.0),
        box_min: DVec3::new(-12.5, -12.5, -1.5),
        box_max: DVec3::new(12.5, 20.5, 9.0),
        colour: Vec3::new(40.0, 42.0, 52.0),
        reach: Some(40.0),
    }
}

/// The static lights.
pub(crate) fn lights() -> Vec<PointLight> {
    vec![
        // Warm light in the middle of the main room.
        PointLight {
            position: DVec3::new(-1.0, -2.0, 3.5),
            box_min: DVec3::new(-11.0, -9.0, -1.0),
            box_max: DVec3::new(9.0, 11.0, 9.0),
            colour: Vec3::new(2.4, 1.7, 1.1),
            reach: None,
        },
        // Cool light near the back wall.
        PointLight {
            position: DVec3::new(5.0, 6.0, 2.5),
            box_min: DVec3::new(-3.0, -2.0, -1.0),
            box_max: DVec3::new(12.0, 11.5, 7.0),
            colour: Vec3::new(0.6, 1.2, 2.4),
            reach: None,
        },
        // Mounted 2 mm under the canopy, like a real ceiling fixture.
        PointLight {
            position: DVec3::new(7.5, -7.5, 4.498),
            box_min: DVec3::new(1.0, -12.0, -1.0),
            box_max: DVec3::new(12.0, -1.0, 6.0),
            colour: Vec3::new(5.0, 3.5, 5.0),
            reach: None,
        },
        // Lights the brick wall and throws its shadow onto the plate. Its
        // height lies exactly on a brick row boundary, as grid snapping
        // makes likely, so a brick's silhouette edges on that boundary give
        // side planes that differ only by their tilt.
        PointLight {
            position: DVec3::new(16.0, -4.5, 2.5),
            box_min: DVec3::new(12.2, -16.0, -6.0),
            box_max: DVec3::new(30.0, 3.5, 14.0),
            colour: Vec3::new(3.0, 3.0, 3.3),
            reach: None,
        },
        // A corridor light west of the partition, shining east through the
        // doorway when the door is open. Snapped to the grid, it lies in the
        // plane y = 1 where the door meets the north jamb, as the brick
        // wall's light lies on a row boundary.
        PointLight {
            position: DVec3::new(-10.5, 1.0, 2.5),
            box_min: DVec3::new(-12.5, -9.0, -1.0),
            box_max: DVec3::new(0.0, 9.0, 6.0),
            colour: Vec3::new(3.0, 2.2, 1.4),
            reach: None,
        },
        // In front of the flush slabs and above them, exactly in the plane
        // of their seam, so their shadows meet on the floor behind them.
        PointLight {
            position: DVec3::new(SLABS_X.1, -11.5, 2.0),
            box_min: DVec3::new(-4.0, -12.5, -1.0),
            box_max: DVec3::new(3.0, -6.0, 4.0),
            colour: Vec3::new(4.0, 4.0, 4.0),
            reach: Some(6.0),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hull::{AUTHORING_GRID, EPSILON};
    use crate::shadow::{ShadowVolume, cap_planes, max_volume_vertices, shadow_volume};

    /// Points along the moving light's whole path, finely enough to catch a
    /// pass through any brush.
    fn moving_path() -> impl Iterator<Item = PointLight> {
        (0..2000).map(|i| moving_light(f64::from(i) * std::f64::consts::TAU / 2000.0))
    }

    /// Every static brush, then every mover at points along its travel.
    fn brushes_and_mover_paths() -> Vec<ConvexHull> {
        let mut all = brushes();
        let movers = movers(all.len());
        all.extend(movers.iter().flat_map(|mover| mover.path(40)));
        all
    }

    /// Every volume, from every light and every point of the moving light's
    /// path, of every brush and every mover wherever it is, fits the slot
    /// `max_volume_vertices` gives its brush.
    #[test]
    fn every_volume_fits_its_slot() {
        let brushes = brushes_and_mover_paths();
        for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
            for brush in &brushes {
                if let Some(volume) = shadow_volume(brush, &light) {
                    let vertices = volume.hull.triangles().count() as u32 * 3;
                    assert!(vertices <= max_volume_vertices(brush), "{vertices} over {}", max_volume_vertices(brush));
                }
            }
        }
    }

    /// Every volume is closed, from every light, along the moving light's
    /// path and along the movers' travel: each face side pairs with exactly
    /// one other, and Euler's formula holds. An open volume miscounts, and
    /// one corner computed twice and left unmerged by welding opens it.
    ///
    /// Checked again with the whole scene kilometres from the origin, by a
    /// whole number of grid steps so the brushes stay as authored. A
    /// plane's `dist` is measured from the origin, so a test of two planes'
    /// `dist` that should hold near the caster drifts with the caster's
    /// distance from it.
    #[test]
    fn every_volume_is_closed() {
        for offset in [DVec3::ZERO, DVec3::new(1024.0, -2048.0, 512.0)] {
            let brushes: Vec<ConvexHull> = brushes_and_mover_paths().iter().map(|b| b.translated(offset)).collect();
            for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
                let light = PointLight {
                    position: light.position + offset,
                    box_min: light.box_min + offset,
                    box_max: light.box_max + offset,
                    ..light
                };
                for brush in &brushes {
                    let Some(volume) = shadow_volume(brush, &light) else { continue };
                    assert!(volume.hull.is_closed(), "a volume from the light at {} is open", light.position);
                }
            }
        }
    }

    /// No corner of a volume lands just off a caster vertex, where the front
    /// cap would stand in front of the lit faces it covers: a corner is
    /// either the vertex exactly or well clear of every one. No squarely lit
    /// cap reaches past its caster. The faces counted as the front cap,
    /// which get their own depth bias, are exactly those on lit caster
    /// faces, and lead the volume's faces. Checked from every light, along
    /// the moving light's path and along the movers' travel.
    #[test]
    fn caps_sit_on_their_casters() {
        let brushes = brushes_and_mover_paths();
        let same_plane = |a: &Plane, b: &Plane| {
            a.normal.to_array().map(f64::to_bits) == b.normal.to_array().map(f64::to_bits)
                && a.dist.to_bits() == b.dist.to_bits()
        };
        for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
            for brush in &brushes {
                let Some(ShadowVolume { hull: volume, cap_faces }) = shadow_volume(brush, &light) else { continue };
                let lit: Vec<Plane> =
                    cap_planes(brush).into_iter().filter(|p| p.signed_distance(light.position) > EPSILON).collect();
                let on_lit = |plane: &Plane| lit.iter().any(|l| same_plane(plane, l));
                assert!(
                    volume.faces.iter().enumerate().all(|(i, face)| on_lit(&face.plane) == (i < cap_faces)),
                    "the front cap isn't the volume's leading faces, from the light at {}",
                    light.position
                );
                let nearest = |p: DVec3| brush.vertices.iter().map(|v| v.distance(p)).fold(f64::MAX, f64::min);
                for &corner in &volume.vertices {
                    let distance = nearest(corner);
                    assert!(
                        distance == 0.0 || distance > 1e-2,
                        "a volume corner lies {distance} from a caster vertex, from the light at {}",
                        light.position
                    );
                }
                // Caps of faces lit at more than about 3 degrees. Past a
                // face the light grazes, a side plane can come within
                // `PARALLEL` of the cap's plane and be dropped, and the cap
                // then reaches past the caster, in its own plane.
                // This also leaves out the light box's planes, which can
                // share an unlit face's.
                let brush_planes = cap_planes(brush);
                let reach = brush.vertices.iter().map(|v| v.distance(light.position)).fold(0.0, f64::max);
                let squarely_lit = |plane: &&Plane| plane.signed_distance(light.position) > 0.05 * reach;
                let caps = volume
                    .faces
                    .iter()
                    .filter(|f| brush_planes.iter().filter(squarely_lit).any(|b| same_plane(&f.plane, b)));
                // Corners where the light's box cuts a cap lie on the
                // caster's face too.
                let on_caster = |p: DVec3| brush_planes.iter().all(|plane| plane.signed_distance(p) < AUTHORING_GRID);
                for cap in caps {
                    for &i in &cap.winding {
                        let corner = volume.vertices[i as usize];
                        assert!(
                            on_caster(corner),
                            "a cap corner at {corner} is off its caster, from the light at {}",
                            light.position
                        );
                    }
                }
            }
        }
    }

    /// The moving light comes back to where it started, rather than jumping
    /// there when its phase wraps.
    #[test]
    fn the_moving_lights_path_closes() {
        let whole = crate::moving::LAPS * std::f64::consts::TAU;
        let gap = moving_light(whole).position.distance(moving_light(0.0).position);
        assert!(gap < 1e-9, "the path ends {gap} from its start");
    }

    /// No light is ever in a brush, where that brush would stop casting,
    /// movers included wherever they are, and every light stays in its box.
    /// The moving light also stays at least 10 cm from every brush, though
    /// it can still cross a face's plane well away from the face, which is
    /// where the grazing cases in the tests above come from. The fixture is
    /// meant to sit 2 mm under the canopy.
    #[test]
    fn lights_stay_clear() {
        let brushes = brushes_and_mover_paths();
        let fixed = lights().into_iter().chain([lightning()]).map(|light| (light, 1e-3));
        // The bob differs each lap until the path repeats, so every lap counts.
        let whole = crate::moving::LAPS * std::f64::consts::TAU;
        let moving = (0..20_000).map(|i| moving_light(f64::from(i) * whole / 20_000.0));
        for (light, margin) in fixed.chain(moving.map(|light| (light, 0.1))) {
            assert!(light.position.cmpgt(light.box_min).all() && light.position.cmplt(light.box_max).all());
            for brush in &brushes {
                let outside = brush.faces.iter().any(|face| face.plane.signed_distance(light.position) > margin);
                assert!(outside, "the light at {} is in or touching a brush", light.position);
            }
        }
    }

    /// With the door closed, the corridor light's volumes for the door and
    /// the north jamb would meet on the plane y = 1; the side planes' tilt
    /// makes them overlap across it instead.
    #[test]
    fn closed_door_overlaps_the_jamb() {
        let brushes = brushes();
        let door = movers(brushes.len()).swap_remove(0).hull();
        // Brush corners are welded to a grid, so -8.3 is only close.
        let jamb_min = DVec3::new(PARTITION_X.0, 1.0, 0.0);
        let jamb = brushes.iter().find(|b| b.bounds().0.abs_diff_eq(jamb_min, 1e-2)).expect("north jamb");
        let corridor = lights().into_iter().find(|l| l.position.x < PARTITION_X.0).expect("corridor light");
        assert_eq!(corridor.position.y, 1.0);

        let (_, door_max) = shadow_volume(&door, &corridor).expect("door volume").hull.bounds();
        let (jamb_min, _) = shadow_volume(jamb, &corridor).expect("jamb volume").hull.bounds();
        assert!(door_max.y > 1.0 && jamb_min.y < 1.0, "door to y = {}, jamb from y = {}", door_max.y, jamb_min.y);
    }

    /// The lightning is in its box, outside the room, and every window bar
    /// casts a shadow that reaches the room's floor.
    #[test]
    fn lightning_casts_bars_onto_the_floor() {
        let light = lightning();
        assert!(light.position.cmpgt(light.box_min).all() && light.position.cmplt(light.box_max).all());
        assert!(light.position.y > 12.0, "the lightning is inside the room");

        let bars: Vec<ConvexHull> = barred_window().into_iter().skip(4).collect();
        assert_eq!(bars.len(), 8);
        for bar in &bars {
            let volume = shadow_volume(bar, &light).expect("a bar casts no shadow");
            let (min, _) = volume.hull.bounds();
            assert!(min.z <= 0.0 && min.y < 11.0, "a bar's shadow stops short of the floor: {min}");
        }
    }

    /// Fitting a light keeps its reach, and only ever shrinks its box, to
    /// within the scene and the reach.
    #[test]
    fn fitting_keeps_the_reach_and_shrinks_the_box() {
        let brushes = brushes();
        let bounds = crate::scene_bounds(&brushes, &movers(brushes.len()));
        for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
            let reach = light.falloff_radius();
            let (min, max) = (light.box_min, light.box_max);
            let fitted = PointLight { ..light }.fitted(bounds);
            assert_eq!(fitted.falloff_radius(), reach);
            assert!(fitted.box_min.cmpge(min).all() && fitted.box_max.cmple(max).all());
            assert!(fitted.box_min.cmpge(bounds.0).all() && fitted.box_max.cmple(bounds.1).all());
            assert!((fitted.box_max - fitted.position).max_element() <= reach + 1e-9);
            assert!((fitted.position - fitted.box_min).max_element() <= reach + 1e-9);
        }
    }

    /// As `every_volume_is_closed`, from the lights fitted to the brushes, as
    /// the cart fits them to the brushes and the enclosure. Their boxes are
    /// the volumes' back caps, and without the enclosure, the lightning ends
    /// up outside its own.
    #[test]
    fn fitted_volumes_are_closed() {
        let brushes = brushes_and_mover_paths();
        let statics = super::brushes();
        let bounds = crate::scene_bounds(&statics, &movers(statics.len()));
        for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
            let light = light.fitted(bounds);
            for brush in &brushes {
                let Some(volume) = shadow_volume(brush, &light) else { continue };
                assert!(volume.hull.is_closed(), "a volume from the fitted light at {} is open", light.position);
            }
        }
    }

    /// Every brush, every mover over its whole travel, every light and every
    /// viewpoint lies inside the enclosure, so its walls, which cast no
    /// shadows, would only ever shadow the outside.
    #[test]
    fn everything_is_enclosed() {
        let (lo, hi) = ENCLOSURE_INSIDE;
        let inside = |p: DVec3| p.cmpgt(lo).all() && p.cmplt(hi).all();
        let statics = brushes();
        let bounds = crate::scene_bounds(&statics, &movers(statics.len()));
        assert!(inside(bounds.0) && inside(bounds.1), "brushes reach {bounds:?}");
        for light in lights().into_iter().chain([lightning()]).chain(moving_path()) {
            assert!(inside(light.position), "a light at {}", light.position);
        }
        for (name, camera) in viewpoints() {
            assert!(inside(camera.eye), "the {name} viewpoint");
        }
    }
}
