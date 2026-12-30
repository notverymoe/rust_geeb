//! Drawable surfaces: the level build's output, in the three steps the
//! [`geometry`](super) module lists, with the vertex format every mesh the
//! G-buffer pass draws shares: brushes, trash piles and balls.
//!
//! A GPU draws triangles, each three *vertices*: a position, and whatever
//! else the shaders need, interpolated across the triangle. Here that's
//! the surface's normal, for lighting; its texture coordinates (*UVs*),
//! where in the material's image each point of the face reads; two
//! weights the debug edge overlay draws from; and which material it wears
//! ([`Vertex`]). A brush face is a convex polygon, so it splits into a fan of
//! triangles about its centre.
//!
//! The level is drawn as *triangle soup*: every triangle's three vertices
//! written out in full, none shared. A shared vertex would save memory,
//! but each face needs its own normal and UVs at a corner anyway, and the
//! level is small.

use super::hull::{ConvexHull, Face};
use super::texture::planar_uv;
use glam::{DVec2, DVec3};

/// Which material a surface wears: a layer of the renderer's material
/// textures, in the order `make-textures.py` packs them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Layer {
    Carpet,
    Brick,
    Wood,
    Rubber,
}

/// One face of a brush: a convex polygon, possibly with extra corners
/// along its edges once the T-junction step has run.
pub(crate) struct SurfacePolygon {
    pub(crate) corners: Vec<DVec3>,
    /// Each corner's UV, fixed when the polygon was made and never derived
    /// from `corners` again (`brush_faces`).
    pub(crate) uvs: Vec<DVec2>,
    pub(crate) normal: DVec3,
    pub(crate) layer: Layer,
}

impl SurfacePolygon {
    /// The polygon of one brush face, with UVs from the face's corners as
    /// the planes put them, before welding, in a frame whose origin is
    /// `origin`, wearing `layer`.
    ///
    /// Snapping to the authoring grid moves each corner by up to half a
    /// grid step, so UVs taken from snapped corners would shift by as much,
    /// differently on every brush. Taking them before snapping keeps them
    /// where the brush was authored, and the frame lets a mover keep the
    /// UVs of its rest place.
    fn new(brush: &ConvexHull, face: &Face, origin: DVec3, layer: Layer) -> Self {
        Self {
            corners: face.winding.iter().map(|&i| brush.vertices[i as usize]).collect(),
            uvs: face.unwelded.iter().map(|&p| planar_uv(p - origin, face.plane.normal)).collect(),
            normal: face.plane.normal,
            layer,
        }
    }

    /// Triangles fanned from the polygon's centre, each corner with its UV.
    /// The centre's UV is the corners' average, as its position is. The
    /// centre comes first in every triangle, so the side opposite it is
    /// always a side of the polygon.
    ///
    /// A fan from a corner would not do. Its triangles along the two edges
    /// at that corner are degenerate, so those edges would be drawn by the
    /// neighbouring full-length diagonal instead, and any corners inserted
    /// there would be skipped again. From the centre, every edge segment is
    /// the base of a real triangle.
    pub(crate) fn triangles(&self) -> impl Iterator<Item = [(DVec3, DVec2); 3]> + '_ {
        let count = self.corners.len();
        let centre = self.corners.iter().copied().sum::<DVec3>() / count as f64;
        let centre_uv = self.uvs.iter().copied().sum::<DVec2>() / count as f64;
        let corner = move |i: usize| (self.corners[i % count], self.uvs[i % count]);
        (0..count).map(move |i| [(centre, centre_uv), corner(i), corner(i + 1)])
    }
}

/// Every face of every brush, as the hulls give them, with UVs in world
/// space. `layer` says what each wears, from its brush and its normal.
pub(crate) fn brush_faces(brushes: &[ConvexHull], layer: impl Fn(&ConvexHull, DVec3) -> Layer) -> Vec<SurfacePolygon> {
    let mut polygons = Vec::new();
    for brush in brushes {
        polygons.extend(
            brush
                .faces
                .iter()
                .map(|face| SurfacePolygon::new(brush, face, DVec3::ZERO, layer(brush, face.plane.normal))),
        );
    }
    polygons
}

/// Every face of a mover's brush, `offset` from its rest place, with the
/// UVs it has at rest, so its texture travels with it. Movers are wooden.
pub(crate) fn mover_faces(brush: &ConvexHull, offset: DVec3) -> Vec<SurfacePolygon> {
    brush.faces.iter().map(|face| SurfacePolygon::new(brush, face, offset, Layer::Wood)).collect()
}

/// A surface vertex as the GPU reads it, flattened by
/// [`floats`](Self::floats). The renderer's vertex buffer layout must list
/// these fields in this order.
#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub(crate) position: [f32; 3],
    pub(crate) normal: [f32; 3],
    pub(crate) uv: [f32; 2],
    /// Where the vertex lies on its triangle's polygon side, for the debug
    /// edge overlay. Every triangle is fanned from the polygon's centre, so
    /// the side opposite the centre is a polygon side, or a piece of one
    /// between inserted corners. The first value is 1 at the centre and 0
    /// at both corners, so 0 exactly along that side; the overlay draws a
    /// line where it nears 0. The second runs from 0 at the triangle's
    /// first corner to 1 at its second, and the overlay leaves a break
    /// where it nears either, marking every corner.
    pub(crate) edge: [f32; 2],
    pub(crate) layer: Layer,
}

impl Vertex {
    /// Floats per vertex in the vertex buffer.
    pub(crate) const FLOATS: usize = 11;

    /// The vertex's fields as the vertex buffer holds them.
    pub(crate) const fn floats(&self) -> [f32; Self::FLOATS] {
        let [px, py, pz] = self.position;
        let [nx, ny, nz] = self.normal;
        let [u, v] = self.uv;
        let [across, along] = self.edge;
        [px, py, pz, nx, ny, nz, u, v, across, along, self.layer as u8 as f32]
    }
}

/// The finished level geometry.
pub(crate) struct SurfaceMesh {
    /// Triangle list covering every surface.
    pub(crate) triangles: Vec<Vertex>,
}

impl SurfaceMesh {
    pub(crate) fn new(polygons: &[SurfacePolygon]) -> Self {
        let triangles = polygons
            .iter()
            .flat_map(|polygon| {
                polygon.triangles().flat_map(|triangle| {
                    // The centre comes first, then the side's two corners.
                    let edges = [[1.0, 0.5], [0.0, 0.0], [0.0, 1.0]];
                    triangle.into_iter().zip(edges).map(|((position, uv), edge)| Vertex {
                        position: position.as_vec3().to_array(),
                        normal: polygon.normal.as_vec3().to_array(),
                        uv: uv.as_vec2().to_array(),
                        edge,
                        layer: polygon.layer,
                    })
                })
            })
            .collect();
        Self { triangles }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::hull::AUTHORING_GRID;
    use crate::geometry::texture::WORLD_UNITS_PER_REPEAT;
    use crate::geometry::tjunction::insert_corners;
    use crate::scenes;

    /// Every mover's surfaces keep the UVs they have at rest wherever it
    /// is along its travel, so its texture travels with it. A moved corner
    /// is its rest corner plus the offset, and its UV is taken that offset
    /// back, so only the rounding of that add and subtract remains.
    #[test]
    fn movers_keep_their_rest_uvs() {
        let first = scenes::room::brushes().len();
        for mut mover in scenes::room::movers(first) {
            let rest: Vec<Vec<DVec2>> = mover_faces(&mover.hull(), mover.offset()).into_iter().map(|p| p.uvs).collect();
            for _ in 0..200 {
                mover.advance(0.05);
                let moved = mover_faces(&mover.hull(), mover.offset());
                assert_eq!(moved.len(), rest.len());
                for (polygon, rest_uvs) in moved.iter().zip(&rest) {
                    for (uv, rest_uv) in polygon.uvs.iter().zip(rest_uvs) {
                        assert!(
                            uv.abs_diff_eq(*rest_uv, 1e-12),
                            "a UV moved from {rest_uv} to {uv}, {} from rest",
                            mover.offset()
                        );
                    }
                }
            }
        }
    }

    /// A corner the T-junction step inserts gets the UV the face's
    /// projection gives at that point, to within how far the corner can
    /// lie off the edge.
    #[test]
    fn inserted_corners_get_the_face_uv_there() {
        let brushes = scenes::room::brushes();
        let mut polygons = brush_faces(&brushes, |_, _| Layer::Brick);
        let before: usize = polygons.iter().map(|p| p.corners.len()).sum();
        insert_corners(&mut polygons, &brushes);
        let after: usize = polygons.iter().map(|p| p.corners.len()).sum();
        assert!(after > before, "the scene has no T-junctions to test");
        for polygon in &polygons {
            for (&corner, &uv) in polygon.corners.iter().zip(&polygon.uvs) {
                let expected = planar_uv(corner, polygon.normal);
                assert!(
                    uv.abs_diff_eq(expected, 1e-3),
                    "a corner at {corner} has UV {uv}, the face has {expected} there"
                );
            }
        }
    }

    /// Welding moves a drawn corner while its UV stays with the authored
    /// corner, so the texture warps across each face by as much as welding
    /// moved its corners, and no more: within half a grid step on each of
    /// the two axes the face's projection keeps. Checked for every static
    /// face, and for the movers in their own frame along their travel.
    #[test]
    fn welding_warps_textures_by_less_than_a_step() {
        let bound = AUTHORING_GRID * std::f64::consts::FRAC_1_SQRT_2 + 1e-9;
        let check = |polygons: &[SurfacePolygon], origin: DVec3| {
            for polygon in polygons {
                for (&corner, &uv) in polygon.corners.iter().zip(&polygon.uvs) {
                    let shift = (planar_uv(corner - origin, polygon.normal) - uv) * WORLD_UNITS_PER_REPEAT;
                    assert!(
                        shift.length() <= bound,
                        "the texture at {corner} is {} off the drawn corner",
                        shift.length()
                    );
                }
            }
        };
        let brushes = scenes::room::brushes();
        check(&brush_faces(&brushes, |_, _| Layer::Brick), DVec3::ZERO);
        for mut mover in scenes::room::movers(brushes.len()) {
            for _ in 0..200 {
                mover.advance(0.05);
                check(&mover_faces(&mover.hull(), mover.offset()), mover.offset());
            }
        }
    }
}
