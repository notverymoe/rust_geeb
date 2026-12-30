//! Texture coordinates for brush faces.
//!
//! A texture coordinate, or *UV*, says where in the material's image a
//! point of a surface reads its colour: `u` across the image, `v` down it,
//! each running 0 to 1 over one copy. The texture repeats, so past 1 it
//! starts again, tiling the surface. Each vertex carries one, and the GPU
//! interpolates them across the triangle.
//!
//! TrenchBroom's Valve 220 format stores, per face, two texture axes in
//! world space plus an offset and a scale. A vertex's UV is its world
//! position projected onto those axes: `u` is
//! `dot(position, u_axis) / scale.x + offset.x`, and likewise for `v`.
//!
//! Each face corner's UV is fixed once, from the corner as the brush's
//! planes put it, before snapping moves it onto the authoring grid, and in
//! the brush's own frame: the world for a static brush, its rest place for
//! a mover. So the texture stays where the brush was authored, off the
//! drawn corners by no more than the snap moved them, and a mover's texture
//! travels with it.
//!
//! The projection is linear, so a corner the T-junction step inserts takes
//! the UV at its place along the edge.
//!
//! The scene's brushes are built in code without texture axes, so every
//! face uses the default a new face gets in Quake-family editors: the two
//! world axes perpendicular to the normal's largest component (paraxial
//! projection). On a wall, v runs up, so a brick pattern's courses lie level
//! whichever way the wall faces. Faces at an angle to every axis, such as the
//! 45° cube and the octagonal pillar, show the stretch this gives, as they
//! would in an editor before the mapper aligns them.

use glam::{DVec2, DVec3};

/// World units covered by one repeat of the texture.
pub(crate) const WORLD_UNITS_PER_REPEAT: f64 = 2.0;

/// Paraxial planar UV for a point on a face with the given normal.
pub(crate) fn planar_uv(point: DVec3, normal: DVec3) -> DVec2 {
    let n = normal.abs();
    let (u, v) = if n.x >= n.y && n.x >= n.z {
        (point.y, point.z)
    } else if n.y >= n.z {
        (point.x, point.z)
    } else {
        (point.x, point.y)
    };
    DVec2::new(u, v) / WORLD_UNITS_PER_REPEAT
}
