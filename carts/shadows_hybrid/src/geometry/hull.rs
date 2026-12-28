//! Convex hulls defined by planes: brushes, shadow volumes, light boxes and
//! the camera's near-plane pyramid all use the same representation.
//!
//! # Planes and half-spaces
//!
//! A plane is the set of points `p` with `normal · p = dist`, for a unit
//! `normal` ([`Plane`]). `normal · p - dist` is then the signed distance
//! from the plane: positive in front, where the normal points, negative
//! behind. Everything behind a plane is a *half-space*.
//!
//! A shape is *convex* when the straight line between any two of its
//! points stays inside it. Every convex polyhedron is the intersection of
//! half-spaces, one per face, each plane's normal pointing out: a point is
//! inside when it's behind every plane. That's how Quake-family level
//! editors, TrenchBroom among them, store level geometry: as *brushes*,
//! each a short list of planes. A box is six; a wedge five.
//!
//! # From planes to polygons
//!
//! Drawing needs each face as a polygon, and shadows need the edges where
//! faces meet. `ConvexHull`'s constructors find both:
//!
//! 1. Each plane starts as a square lying in it, far larger than anything
//!    in the level.
//! 2. Every other plane clips it, keeping the part behind: what survives
//!    is exactly that plane's face. A plane clipped to nothing bounds
//!    nothing, and gives no face.
//! 3. The corners are welded (below), so faces meeting at a corner index
//!    one shared vertex.
//! 4. Each face lists its corners counter-clockwise seen from outside, so
//!    two faces sharing an edge walk it in opposite directions; matching
//!    each side with its reverse finds every edge, and the two faces on it.
//!
//! All of it runs in f64; only drawing converts to f32.
//!
//! # Welding
//!
//! Each face computes its corners separately, by its own clips, so the
//! same corner comes out a hair differently on each face that meets it.
//! Left so, the faces wouldn't share their edges exactly, and a shadow
//! volume built from them could have cracks. So corners are welded, in
//! one of two ways:
//!
//! - **Authored brushes** (`authored`, `authored_box`), the level as a map
//!   gives it, snap to `AUTHORING_GRID`, as an editor like TrenchBroom
//!   places them on a grid.
//! - **Everything built in the engine** (`from_planes`): shadow volumes,
//!   the camera's near pyramid, test shapes. Corners closer than
//!   `WELD_DISTANCE` merge, and keep their float positions. Nothing in the
//!   engine lies on the authoring grid; a mover, once it moves, never does.
//!
//! Movers aren't rebuilt from planes as they move at all: `translated`
//! moves the authored hull as it is.

use glam::DVec3;
use std::collections::HashMap;
use std::ops::Range;

/// Tolerance for plane classification, in world units.
pub(crate) const EPSILON: f64 = 1e-6;

/// How close to 1 the dot product of two planes' normals must be for them
/// to count as one plane: within about 4.5e-5 radians.
pub(crate) const PARALLEL: f64 = 1e-9;

/// Distance used to build the initial polygon on each plane before clipping.
const HUGE: f64 = 1e6;

/// The grid authored brushes snap to: an editor's, at 1024 steps per unit.
pub(crate) const AUTHORING_GRID: f64 = 1.0 / 1024.0;

/// How close two corners built in the engine must be to merge.
///
/// A corner starts on a polygon `HUGE` wide, so clipping leaves it about
/// f64 epsilon times `HUGE` from exact, 2.2e-10. Where it's the meeting of
/// two nearly parallel planes, that error grows by one over the angle
/// between them, and distinct planes are at least about 4.5e-5 radians
/// apart (`PARALLEL`), giving 5e-6. This is twenty times that: a tenth of
/// a millimetre at metre scale, far below any feature worth keeping.
const WELD_DISTANCE: f64 = 1e-4;

/// How close a corner must be to an anchor to become it: four authoring
/// grid steps.
///
/// On a face that stays planar when its corners snap, a volume's cap
/// corners come within rounding of the caster's vertices, under 1e-6;
/// anchoring makes them exact. A face turned against every axis is
/// generally left slightly non-planar by the snap, so a cap through its
/// corners can miss them by much more, and this radius allows for it.
const ANCHOR_RADIUS: f64 = 4.0 * AUTHORING_GRID;

/// How a hull's corners are welded.
#[derive(Clone, Copy)]
enum Weld {
    /// Snapped to `AUTHORING_GRID`.
    Grid,
    /// Merged within `WELD_DISTANCE`, keeping float positions.
    Distance,
}

/// A plane `normal . p = dist`, with the normal pointing out of the solid.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plane {
    pub(crate) normal: DVec3,
    pub(crate) dist: f64,
}

impl Plane {
    pub(crate) fn new(normal: DVec3, point: DVec3) -> Self {
        let normal = normal.normalize();
        Self { normal, dist: normal.dot(point) }
    }

    /// Positive in front of the plane (outside the solid), negative behind.
    pub(crate) fn signed_distance(&self, p: DVec3) -> f64 {
        self.normal.dot(p) - self.dist
    }
}

/// One polygonal face of a hull, wound counter-clockwise seen from outside.
pub(crate) struct Face {
    pub(crate) plane: Plane,
    pub(crate) winding: Vec<u32>,
    /// Each corner of `winding` where the planes put it, before welding
    /// moved it. Anything that should follow the authored brush rather than
    /// the weld, such as UVs, is taken from these.
    pub(crate) unwelded: Vec<DVec3>,
}

/// An edge shared by exactly two faces; the basis of silhouette detection.
///
/// `faces[0]` walks the edge from `vertices[0]` to `vertices[1]`, and
/// `faces[1]` the other way. The compute shader relies on this to wind the
/// side faces it extrudes.
#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) vertices: [u32; 2],
    pub(crate) faces: [u32; 2],
}

/// A closed convex polyhedron with face and edge adjacency.
pub(crate) struct ConvexHull {
    pub(crate) vertices: Vec<DVec3>,
    pub(crate) faces: Vec<Face>,
    pub(crate) edges: Vec<Edge>,
}

impl ConvexHull {
    /// Builds the hull bounded by `planes`, or `None` if they enclose nothing,
    /// welding corners within `WELD_DISTANCE`, for shapes built in the
    /// engine. Redundant planes are dropped because their faces clip away to
    /// nothing.
    pub(crate) fn from_planes(planes: &[Plane]) -> Option<Self> {
        Self::build(planes, &[], Weld::Distance)
    }

    /// As `from_planes`, but any corner within `ANCHOR_RADIUS` of one of
    /// `anchors` becomes exactly that anchor.
    ///
    /// Shadow volumes pass their caster's vertices, so the front cap's
    /// corners are the caster's own and not merely close to them. The cap
    /// corner and the caster's vertex are computed from different planes,
    /// so without anchors they would only agree to within rounding, or
    /// within the authoring snap on a face the snap left non-planar.
    pub(crate) fn from_planes_anchored(planes: &[Plane], anchors: &[DVec3]) -> Option<Self> {
        Self::build(planes, anchors, Weld::Distance)
    }

    /// Builds an authored brush from its planes, as a map gives them, with
    /// corners snapped to `AUTHORING_GRID`.
    pub(crate) fn authored(planes: &[Plane]) -> Option<Self> {
        Self::build(planes, &[], Weld::Grid)
    }

    /// An authored axis-aligned box brush.
    pub(crate) fn authored_box(min: DVec3, max: DVec3) -> Self {
        Self::authored(&box_planes(min, max)).expect("box must be non-empty")
    }

    /// The same hull moved by `offset`, with nothing rebuilt or welded
    /// again: every vertex, unwelded corner and plane moves, and its faces
    /// and edges stay as they are. A mover moves this way, so its shape and
    /// its texture stay exactly those it was authored with.
    pub(crate) fn translated(&self, offset: DVec3) -> Self {
        let faces = self
            .faces
            .iter()
            .map(|face| Face {
                plane: Plane { normal: face.plane.normal, dist: face.plane.dist + face.plane.normal.dot(offset) },
                winding: face.winding.clone(),
                unwelded: face.unwelded.iter().map(|&p| p + offset).collect(),
            })
            .collect();
        Self { vertices: self.vertices.iter().map(|&v| v + offset).collect(), faces, edges: self.edges.clone() }
    }

    fn build(planes: &[Plane], anchors: &[DVec3], weld: Weld) -> Option<Self> {
        // Coincident planes would each keep a copy of the same face, since
        // clipping by a coplanar plane leaves the polygon intact. A doubled
        // face counts twice in the stencil and leaks light, so keep the
        // first of each. Shadow volumes produce them where a light's box
        // lies in a lit face's plane, as grid-snapped maps make likely.
        //
        // Only planes that truly coincide are merged. When the light lies in
        // a brush face's plane, every silhouette edge on that face yields
        // that plane as a side plane, but each is turned slightly about its
        // own edge, leaving them about a thousandth of a radian apart. They
        // are distinct faces, and merging them would let the volume
        // overhang its caster.
        let mut unique: Vec<Plane> = Vec::with_capacity(planes.len());
        for plane in planes {
            let duplicate = unique
                .iter()
                .any(|u| u.normal.dot(plane.normal) > 1.0 - PARALLEL && (u.dist - plane.dist).abs() < WELD_DISTANCE);
            if !duplicate {
                unique.push(*plane);
            }
        }
        let planes = unique.as_slice();

        let mut welder = Welder { weld, anchors, vertices: Vec::new(), grid: HashMap::new() };
        let mut faces = Vec::new();

        for (i, plane) in planes.iter().enumerate() {
            let mut polygon = base_polygon(plane);
            for (j, clipper) in planes.iter().enumerate() {
                if i != j {
                    polygon = clip_polygon(&polygon, clipper);
                    if polygon.len() < 3 {
                        break;
                    }
                }
            }
            if polygon.len() < 3 {
                continue;
            }

            let mut winding: Vec<u32> = Vec::with_capacity(polygon.len());
            let mut unwelded: Vec<DVec3> = Vec::with_capacity(polygon.len());
            for p in polygon {
                let index = welder.weld(p);
                // Welding can collapse slivers; skip repeated corners.
                if winding.last() != Some(&index) && winding.first() != Some(&index) {
                    winding.push(index);
                    unwelded.push(p);
                }
            }
            if winding.len() >= 3 {
                faces.push(Face { plane: *plane, winding, unwelded });
            }
        }

        if faces.len() < 4 {
            return None;
        }
        let edges = build_edges(&faces);
        Some(Self { vertices: welder.vertices, faces, edges })
    }

    /// Axis-aligned box hull built in the engine.
    #[cfg(test)]
    pub(crate) fn from_box(min: DVec3, max: DVec3) -> Self {
        Self::from_planes(&box_planes(min, max)).expect("box must be non-empty")
    }

    /// The plane through face `face`'s corners as welded, which is what gets
    /// drawn. The face's own plane is the one it was built from, and on an
    /// authored brush the welded corners lie up to half a grid step off it.
    ///
    /// The normal is Newell's: the sum of the cross products of consecutive
    /// corners, which for a welded face left slightly non-planar is a best
    /// fit, and for a planar one is exact. The distance averages the corners'.
    pub(crate) fn welded_plane(&self, face: usize) -> Plane {
        let winding = &self.faces[face].winding;
        let corner = |k: usize| self.vertices[winding[k % winding.len()] as usize];
        let normal: DVec3 = (0..winding.len()).map(|k| corner(k).cross(corner(k + 1))).sum();
        let normal = normal.normalize();
        let dist = (0..winding.len()).map(|k| normal.dot(corner(k))).sum::<f64>() / winding.len() as f64;
        Plane { normal, dist }
    }

    /// The average of face `face`'s welded corners: where a GPU-built front
    /// cap fans from. A surface fans from the same point unless the
    /// T-junction step gave it corners of its own; a mover's never gains
    /// any, so its caps are its surfaces' own triangles.
    pub(crate) fn face_centre(&self, face: usize) -> DVec3 {
        let winding = &self.faces[face].winding;
        winding.iter().map(|&i| self.vertices[i as usize]).sum::<DVec3>() / winding.len() as f64
    }

    /// Whether every face side is paired with exactly one other face's side,
    /// which is what makes a hull closed: Euler's formula holds and the
    /// sides add up to twice the edges.
    #[cfg(test)]
    pub(crate) fn is_closed(&self) -> bool {
        let sides: usize = self.faces.iter().map(|f| f.winding.len()).sum();
        let euler = self.vertices.len() + self.faces.len() == self.edges.len() + 2;
        sides == self.edges.len() * 2 && euler
    }

    /// Average of the vertices: a point strictly inside the hull, used to
    /// orient planes outward.
    pub(crate) fn centroid(&self) -> DVec3 {
        let sum: DVec3 = self.vertices.iter().copied().sum();
        sum / self.vertices.len() as f64
    }

    /// Axis-aligned bounding box, as `(min, max)`.
    pub(crate) fn bounds(&self) -> (DVec3, DVec3) {
        let mut min = DVec3::splat(f64::MAX);
        let mut max = DVec3::splat(f64::MIN);
        for v in &self.vertices {
            min = min.min(*v);
            max = max.max(*v);
        }
        (min, max)
    }

    /// Separating axis test against another convex hull. Candidate axes are
    /// both hulls' face normals and the cross products of their edges.
    pub(crate) fn intersects(&self, other: &Self) -> bool {
        let edge_directions = |hull: &Self| -> Vec<DVec3> {
            hull.edges
                .iter()
                .map(|e| hull.vertices[e.vertices[1] as usize] - hull.vertices[e.vertices[0] as usize])
                .collect()
        };
        let ours = edge_directions(self);
        let theirs = edge_directions(other);

        let face_axes = self.faces.iter().chain(&other.faces).map(|f| f.plane.normal);
        let edge_axes = ours.iter().flat_map(|a| theirs.iter().map(move |b| a.cross(*b)));

        face_axes.chain(edge_axes).all(|axis| {
            if axis.length_squared() < EPSILON {
                // Parallel edges give no usable axis.
                return true;
            }
            let (a_min, a_max) = self.project(axis);
            let (b_min, b_max) = other.project(axis);
            a_min <= b_max && b_min <= a_max
        })
    }

    /// The interval covered by the hull's vertices along `axis`.
    fn project(&self, axis: DVec3) -> (f64, f64) {
        self.vertices.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| {
            let d = axis.dot(*v);
            (lo.min(d), hi.max(d))
        })
    }

    /// Fan-triangulated faces as triangle soup, wound counter-clockwise
    /// seen from outside. Larger faces fan from their centre, the corners'
    /// average, as brush surfaces do (`geometry/surface.rs`). Triangles are
    /// emitted whole: surfaces fan those too, for the edge overlay, but a
    /// triangle is always planar, so the two differ only by rounding.
    ///
    /// The fans must match because snapping can leave a turned face
    /// slightly non-planar, so different triangulations of the same corners
    /// put different depths inside it. A shadow volume's front cap is drawn
    /// over its caster's lit faces, and fanned another way it would sit in
    /// front of part of them: a geometric offset, which seen head-on no
    /// depth bias covers. On a planar face, different triangles differ
    /// only by rounding, which the caps' own bias covers (`CAP_BIAS` in
    /// `renderer/pipelines.rs`).
    pub(crate) fn triangles(&self) -> impl Iterator<Item = [DVec3; 3]> + '_ {
        self.face_triangles(0..self.faces.len())
    }

    /// The triangles of the faces at `faces` only, as
    /// [`triangles`](Self::triangles) gives them.
    pub(crate) fn face_triangles(&self, faces: Range<usize>) -> impl Iterator<Item = [DVec3; 3]> + '_ {
        self.faces[faces].iter().flat_map(move |face| {
            let corners: Vec<DVec3> = face.winding.iter().map(|&i| self.vertices[i as usize]).collect();
            let count = corners.len();
            let centre = corners.iter().copied().sum::<DVec3>() / count as f64;
            let fan: Vec<[DVec3; 3]> = if count == 3 {
                vec![[corners[0], corners[1], corners[2]]]
            } else {
                (0..count).map(|i| [centre, corners[i], corners[(i + 1) % count]]).collect()
            };
            fan
        })
    }
}

/// The six outward planes of an axis-aligned box.
pub(crate) fn box_planes(min: DVec3, max: DVec3) -> [Plane; 6] {
    [
        Plane::new(DVec3::X, max),
        Plane::new(DVec3::NEG_X, min),
        Plane::new(DVec3::Y, max),
        Plane::new(DVec3::NEG_Y, min),
        Plane::new(DVec3::Z, max),
        Plane::new(DVec3::NEG_Z, min),
    ]
}

/// A huge square lying on `plane`, wound counter-clockwise around its normal.
fn base_polygon(plane: &Plane) -> Vec<DVec3> {
    let n = plane.normal;
    let helper = if n.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
    let u = helper.cross(n).normalize() * HUGE;
    let v = n.cross(u);
    let origin = n * plane.dist;
    vec![origin - u - v, origin + u - v, origin + u + v, origin - u + v]
}

/// Sutherland-Hodgman: keep the part of `polygon` behind `clipper`.
fn clip_polygon(polygon: &[DVec3], clipper: &Plane) -> Vec<DVec3> {
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        let da = clipper.signed_distance(a);
        let db = clipper.signed_distance(b);
        if da <= EPSILON {
            out.push(a);
        }
        let crosses = (da > EPSILON && db < -EPSILON) || (da < -EPSILON && db > EPSILON);
        if crosses {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
    out
}

/// Merges the corners faces compute separately into shared vertices.
struct Welder<'a> {
    weld: Weld,
    /// Positions a corner nearby becomes exactly (`from_planes_anchored`).
    anchors: &'a [DVec3],
    vertices: Vec<DVec3>,
    /// Grid point to vertex, for `Weld::Grid`.
    grid: HashMap<[i64; 3], u32>,
}

impl Welder<'_> {
    /// The index of the vertex `p` welds to: the anchor within
    /// `ANCHOR_RADIUS` if there is one, then, by grid, its grid point, or by
    /// distance, the first vertex within `WELD_DISTANCE`. Otherwise it
    /// becomes a new vertex.
    ///
    /// Merging by distance, rather than rounding to a finer grid, never
    /// splits two computations of one corner that happen to straddle a
    /// rounding boundary. The search is linear, but a hull has only tens of
    /// vertices.
    fn weld(&mut self, p: DVec3) -> u32 {
        let target = self
            .anchors
            .iter()
            .copied()
            .find(|anchor| anchor.distance_squared(p) < ANCHOR_RADIUS * ANCHOR_RADIUS)
            .unwrap_or(p);
        match self.weld {
            Weld::Grid => {
                let snapped = (target / AUTHORING_GRID).round();
                let key = [snapped.x as i64, snapped.y as i64, snapped.z as i64];
                *self.grid.entry(key).or_insert_with(|| {
                    self.vertices.push(snapped * AUTHORING_GRID);
                    (self.vertices.len() - 1) as u32
                })
            }
            Weld::Distance => {
                let near =
                    self.vertices.iter().position(|v| v.distance_squared(target) < WELD_DISTANCE * WELD_DISTANCE);
                near.map_or_else(
                    || {
                        self.vertices.push(target);
                        (self.vertices.len() - 1) as u32
                    },
                    |i| i as u32,
                )
            }
        }
    }
}

/// Pairs up face boundaries into edges. Each edge of a closed convex hull is
/// walked once in each direction, by its two faces.
fn build_edges(faces: &[Face]) -> Vec<Edge> {
    let mut open: HashMap<(u32, u32), u32> = HashMap::new();
    let mut edges = Vec::new();
    for (face_index, face) in faces.iter().enumerate() {
        let w = &face.winding;
        for i in 0..w.len() {
            let a = w[i];
            let b = w[(i + 1) % w.len()];
            match open.remove(&(b, a)) {
                Some(other) => edges.push(Edge { vertices: [b, a], faces: [other, face_index as u32] }),
                None => {
                    open.insert((a, b), face_index as u32);
                }
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_closed(hull: &ConvexHull) -> bool {
        hull.is_closed()
    }

    /// Moving a hull keeps its topology and moves every position with it.
    #[test]
    fn translation_moves_everything_and_rebuilds_nothing() {
        let hull = ConvexHull::authored_box(DVec3::ZERO, DVec3::ONE);
        let offset = DVec3::new(0.3, -1.7, 2.0);
        let moved = hull.translated(offset);
        assert!(is_closed(&moved));
        assert_eq!(moved.edges.len(), hull.edges.len());
        for (a, b) in hull.vertices.iter().zip(&moved.vertices) {
            assert_eq!(*a + offset, *b);
        }
        for (face, moved_face) in hull.faces.iter().zip(&moved.faces) {
            assert_eq!(face.winding, moved_face.winding);
            for &corner in &moved_face.unwelded {
                assert!(moved_face.plane.signed_distance(corner).abs() < 1e-9);
            }
        }
    }

    /// Hulls built in the engine keep float positions: a box off the
    /// authoring grid has its corners exactly where its planes meet.
    #[test]
    fn engine_hulls_stay_off_the_grid() {
        let min = DVec3::new(0.123_456_7, -2.0, 0.0);
        let hull = ConvexHull::from_box(min, DVec3::ONE);
        assert!(hull.vertices.iter().any(|v| (v.x - min.x).abs() < 1e-9));
        assert!(
            ConvexHull::authored_box(min, DVec3::ONE).vertices.iter().all(|v| (v.x - min.x).abs() > 1e-6 || v.x > 0.5)
        );
    }

    #[test]
    fn box_has_cube_topology() {
        let hull = ConvexHull::from_box(DVec3::ZERO, DVec3::ONE);
        assert_eq!(hull.vertices.len(), 8);
        assert_eq!(hull.faces.len(), 6);
        assert_eq!(hull.edges.len(), 12);
        assert!(is_closed(&hull));
    }

    /// A doubled plane must not become a doubled face: it would count twice
    /// in stencil.
    #[test]
    fn duplicate_planes_give_one_face() {
        let mut planes = box_planes(DVec3::ZERO, DVec3::ONE).to_vec();
        planes.push(planes[0]);
        let hull = ConvexHull::from_planes(&planes).unwrap();
        assert_eq!(hull.faces.len(), 6);
        assert!(is_closed(&hull));
    }

    #[test]
    fn redundant_plane_is_dropped() {
        let mut planes = box_planes(DVec3::ZERO, DVec3::ONE).to_vec();
        planes.push(Plane::new(DVec3::X, DVec3::splat(5.0)));
        let hull = ConvexHull::from_planes(&planes).unwrap();
        assert_eq!(hull.faces.len(), 6);
    }

    #[test]
    fn empty_intersection_is_none() {
        let planes = [
            Plane::new(DVec3::X, DVec3::ZERO),
            Plane::new(DVec3::NEG_X, DVec3::X),
            Plane::new(DVec3::Y, DVec3::ONE),
            Plane::new(DVec3::NEG_Y, DVec3::ZERO),
            Plane::new(DVec3::Z, DVec3::ONE),
            Plane::new(DVec3::NEG_Z, DVec3::ZERO),
        ];
        assert!(ConvexHull::from_planes(&planes).is_none());
    }

    #[test]
    fn separated_boxes_do_not_intersect() {
        let a = ConvexHull::from_box(DVec3::ZERO, DVec3::ONE);
        let b = ConvexHull::from_box(DVec3::splat(2.0), DVec3::splat(3.0));
        let c = ConvexHull::from_box(DVec3::splat(0.5), DVec3::splat(1.5));
        assert!(!a.intersects(&b));
        assert!(a.intersects(&c));
    }
}
