//! Shadow volumes for convex brushes lit by a bounded point light.
//!
//! A convex brush lit from a point casts a convex shadow: the cone from the
//! light through the brush's silhouette, cut by the brush's lit faces. That
//! region is an intersection of half-spaces, so clipping it to the light's
//! box is just six more planes, and the result is an ordinary
//! `ConvexHull`: finite and closed, so it can be counted into stencil with
//! either z-pass or z-fail.
//!
//! Unlike classic shadow volumes, nothing is extruded to infinity and no
//! caps are stitched on: the planes describe the whole volume, and the
//! hull builder does the geometry.

use crate::hull::{ConvexHull, EPSILON, PARALLEL, Plane, box_planes};
use glam::DVec3;

/// How far each side plane is turned outward about its silhouette edge, in
/// radians. Neighbouring casters' volumes then overlap slightly instead of
/// meeting on a shared plane. On that plane a receiver point sits exactly on
/// both volumes' boundaries, a depth tie that either may lose; with a mover
/// against the world the two planes never even match exactly. Stencil only
/// tests for non-zero, so overlap costs nothing beyond shadows growing by
/// this much per unit of distance past the edge: a millimetre at a metre.
/// Edges of a face the light only grazes turn less (`shadow_volume`).
///
/// Turning rather than pushing keeps the edge on the plane, so the front
/// cap's corners stay the caster's own vertices. Pushed planes moved them,
/// and on a turned brush the cap then tilted in front of its lit faces.
const SIDE_TILT: f64 = 1.0 / 1024.0;

/// A point light whose influence is bounded by an axis-aligned box.
pub(crate) struct PointLight {
    pub(crate) position: DVec3,
    pub(crate) box_min: DVec3,
    pub(crate) box_max: DVec3,
    pub(crate) colour: glam::Vec3,
    /// Where the light's falloff reaches zero, or `None` for the box's
    /// largest half extent. A distant light shining into a small box needs
    /// a reach longer than the box.
    pub(crate) reach: Option<f64>,
}

impl PointLight {
    /// The distance at which the light's falloff reaches zero.
    pub(crate) fn falloff_radius(&self) -> f64 {
        self.reach.unwrap_or_else(|| ((self.box_max - self.box_min) * 0.5).max_element())
    }

    /// The light with its box cut down to where it can light anything: the
    /// scene's bounds, `scene`, and the box around its falloff's reach. Its
    /// reach is pinned first, as by default it follows the box.
    ///
    /// Everything a light does stays inside its box: the screen rectangle
    /// its passes are clipped to, the brushes that cast for it, and how far
    /// their volumes reach. Outside the scene there is nothing to light,
    /// and past the reach the light is zero, so the cut changes no pixel
    /// and shrinks all three. The box may no longer hold the light, as the
    /// lightning's doesn't: nothing needs it to.
    pub(crate) fn fitted(self, scene: (DVec3, DVec3)) -> Self {
        let reach = self.falloff_radius();
        Self {
            box_min: self.box_min.max(scene.0).max(self.position - reach),
            box_max: self.box_max.min(scene.1).min(self.position + reach),
            reach: Some(reach),
            ..self
        }
    }

    fn overlaps(&self, min: DVec3, max: DVec3) -> bool {
        min.cmple(self.box_max).all() && max.cmpge(self.box_min).all()
    }
}

/// One brush's shadow volume from one light.
pub(crate) struct ShadowVolume {
    /// The volume, closed. Its first `cap_faces` faces are the front cap.
    pub(crate) hull: ConvexHull,
    /// How many of `hull`'s faces, from the first, are the front cap: the
    /// caster's lit faces. The renderer biases these apart from the rest.
    pub(crate) cap_faces: usize,
}

/// The most vertices `brush`'s shadow volume can have as triangle soup, from
/// any light: room enough for a slot that every rebuild fits.
///
/// The volume is cut by at most one plane per brush face (the front cap),
/// one per brush edge (the sides) and six (the light's box), so it has at
/// most that many faces, `f`. A convex polyhedron with `f` faces has at most
/// `3f - 6` edges, as each vertex joins at least three. Faces fan from their
/// centre (`ConvexHull::triangles`), one triangle per corner at most, and the
/// corners of all faces number `2e`, so at most `6f - 12` triangles of 3
/// vertices.
pub(crate) const fn max_volume_vertices(brush: &ConvexHull) -> u32 {
    let faces = (brush.faces.len() + brush.edges.len() + 6) as u32;
    3 * (6 * faces - 12)
}

/// The planes a brush's faces give its shadow volumes, one per face in
/// order: each through the face's welded corners, as the face is drawn,
/// not the plane it was authored with.
///
/// The side planes pass through welded corners, so an authored cap plane
/// would meet them off the corners, by the plane's offset divided by the
/// angle between them. For a light grazing a face that is many times the
/// offset: when this was found, a lift's top face half a grid step off gave
/// a cap corner 6 mm out. The authored cap would also float in front of the
/// drawn surface.
pub(crate) fn cap_planes(brush: &ConvexHull) -> Vec<Plane> {
    (0..brush.faces.len()).map(|i| brush.welded_plane(i)).collect()
}

/// The shadow volume of one convex brush, clipped to the light's box.
/// Returns `None` when the brush cannot cast into the light's box.
pub(crate) fn shadow_volume(brush: &ConvexHull, light: &PointLight) -> Option<ShadowVolume> {
    let (min, max) = brush.bounds();
    if !light.overlaps(min, max) {
        return None;
    }

    // A face is lit when the light is in front of its plane, by more than
    // `EPSILON`, the hull builder's rounding tolerance. No margin beyond that
    // is applied for lights that hug a face (e.g. ceiling fixtures). That
    // margin is a fix for infinitely extruded volumes, whose side quads go
    // nearly coplanar with the face. Here the front cap and the light box
    // bound the volume, so it stays a well-conditioned slab, and a margin
    // would stop the hugged brush from casting, leaking light past it.
    //
    // Faces are taken as drawn, through their welded corners (`cap_planes`).
    let faces = cap_planes(brush);
    let lit: Vec<bool> = faces.iter().map(|f| f.signed_distance(light.position) > EPSILON).collect();
    if !lit.iter().any(|&l| l) {
        // The light is inside the brush; nothing escapes to cast.
        return None;
    }

    let mut planes: Vec<Plane> = Vec::new();

    // Front cap: the lit faces themselves, not inset. The cap is coplanar
    // with the lit surface; the cap pipelines' depth bias pushes it behind,
    // so the surface never shadows itself. An inset would instead
    // drop the shadow wherever the brush is thinner than the inset, such as
    // the thin end of a ramp, leaving a gap at the contact.
    for (face, _) in faces.iter().zip(&lit).filter(|(_, l)| **l) {
        planes.push(*face);
    }
    let cap_count = planes.len();

    // Sides: one plane through the light and each silhouette edge, i.e.
    // each edge between a lit face and an unlit face.
    let inside = brush.centroid();
    for edge in &brush.edges {
        if lit[edge.faces[0] as usize] == lit[edge.faces[1] as usize] {
            continue;
        }
        let a = brush.vertices[edge.vertices[0] as usize];
        let b = brush.vertices[edge.vertices[1] as usize];
        let to_light = light.position - a;
        let normal = (b - a).cross(to_light);
        if normal.length_squared() < EPSILON {
            // The light is in line with this edge; the plane is undefined
            // and its neighbours bound the cone anyway.
            continue;
        }
        let mut normal = normal.normalize();
        if normal.dot(inside - a) > 0.0 {
            normal = -normal;
        }
        // Turn the plane about the edge, away from the light's side of it:
        // the volume widens past the edge and narrows on the light's side,
        // where the front cap bounds it anyway. `across` runs in the plane
        // from the edge to the light.
        //
        // The turn must stay short of the lit face on the edge, or the
        // plane would cut it away and leave the volume no cap there, only
        // nearly coplanar side planes meeting at ill-conditioned corners.
        // The angle between the plane and that face has sine `height /
        // across.length()`, the light's height over the face against its
        // distance from the edge, so a light grazing the face gets at most
        // half that angle.
        let along = (b - a).normalize();
        let across = to_light - along * along.dot(to_light);
        let lit_face = if lit[edge.faces[0] as usize] { edge.faces[0] } else { edge.faces[1] };
        let height = faces[lit_face as usize].signed_distance(light.position);
        let tilt = SIDE_TILT.min(0.5 * height / across.length());
        let side = Plane::new(normal + across.normalize() * tilt, a);
        // A light grazing the lit face gives a side plane that is nearly
        // the face's own. Both hold the edge, so near the caster they are
        // one plane, wherever the caster is; keeping both would leave a
        // sliver thinner than the weld distance, whose corners weld
        // together and open the volume. The cap then bounds the volume
        // past the edge in its own plane.
        if side.normal.dot(faces[lit_face as usize].normal) > 1.0 - PARALLEL {
            continue;
        }
        planes.push(side);
    }

    // Back cap: the light's own box, so the volume never reaches infinity.
    planes.extend(box_planes(light.box_min, light.box_max));

    // The hull keeps faces in the order of their planes, and of coinciding
    // planes keeps the first, so the cap's faces lead.
    let caps = &planes[..cap_count];
    let hull = ConvexHull::from_planes_anchored(&planes, &brush.vertices)?;
    let bits = |plane: &Plane| (plane.normal.to_array().map(f64::to_bits), plane.dist.to_bits());
    let same = |a: &Plane, b: &Plane| bits(a) == bits(b);
    let cap_faces = hull.faces.iter().take_while(|face| caps.iter().any(|cap| same(&face.plane, cap))).count();
    Some(ShadowVolume { hull, cap_faces })
}
