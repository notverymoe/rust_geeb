//! The level's geometry on the CPU, all in f64: brushes, and the surfaces
//! drawn from them.
//!
//! A brush is a convex solid given by planes, as a TrenchBroom map gives
//! it: walls, floors, pillars and crates are each one or a few brushes
//! ([`hull`] explains planes, convexity and how a brush becomes polygons).
//! Brushes suit shadow volumes well, as a convex solid's shadow is convex
//! too.
//!
//! The level build turns brushes into drawable surfaces in three steps,
//! each its own function so the cart can show the order:
//!
//! 1. [`surface::brush_faces`]: one polygon per brush face, straight from
//!    the hulls, each corner's texture coordinates fixed as it's made
//!    ([`texture`]).
//! 2. [`tjunction::insert_corners`]: corners added along edges where other
//!    brushes meet them, so the seams between brushes can't crack.
//! 3. [`surface::SurfaceMesh::new`]: triangles with normals, UVs and the
//!    edge weights the debug overlay draws polygon sides from, ready to
//!    upload.
//!
//! Hulls do far more than brushes: shadow volumes, light boxes and the
//! camera's near-plane pyramid are hulls too, and the still shadow volumes
//! are built by the hull builder alone (`volumes::still`).

pub(crate) mod hull;
pub(crate) mod surface;
pub(crate) mod texture;
pub(crate) mod tjunction;
