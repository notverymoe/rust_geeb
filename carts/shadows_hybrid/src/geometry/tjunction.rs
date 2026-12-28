//! Level build step: removing T-junctions from static brush surfaces.
//!
//! A T-junction is a corner of one brush that lies on the middle of
//! another brush's edge, without being a vertex of that edge. After
//! projection and snapping to the rasterizer's subpixel grid, the corner no
//! longer lies exactly on the long edge, and pixels along the seam can be
//! covered by neither side: a crack.
//!
//! The fix inserts every such corner into the long edge, so both sides of
//! the seam share exact vertices and the rasterizer's fill rules close it.
//!
//! - Shape: inserted points already lie on the edge, so nothing moves.
//! - UVs: each corner's UV was fixed when its polygon was made. An inserted
//!   corner takes the UV at its place along the edge, between the edge's
//!   ends' UVs. A face's UVs are a planar projection, so they run evenly
//!   along any line on it.
//! - Shadows: shadow volumes are built from plane sets, not from these
//!   polygons, so they are untouched. The extra corners do make a lit
//!   face's surface different triangles from its volume's front cap, which
//!   the caps' own depth bias covers (`CAP_BIAS` in `renderer/pipelines.rs`).
//!
//! Only static brushes are processed: their neighbours never change. The
//! movers skip this step, since their edges slide past their neighbours'
//! corners and there is nothing fixed to insert. A mover built from several
//! brushes could run it against its own brushes, which move together.

use super::hull::ConvexHull;
use super::surface::SurfacePolygon;
use glam::DVec3;

/// A corner within this distance of an edge's line counts as lying on it.
/// The level's brushes are snapped to the 1/1024 authoring grid, which can
/// move a corner off the exact line by up to half a cell diagonal.
const ON_EDGE: f64 = 1.0 / 1024.0;

/// A corner this close to an edge's end is that end. Distinct snapped
/// corners are at least one grid cell apart, so this can be tiny: two
/// brushes' corners a single cell apart are both real and both needed.
const SAME_POINT: f64 = 1e-9;

/// Inserts, into every polygon's edges, the brush corners lying strictly
/// inside them.
///
/// This compares every edge with every corner, which is fine for a small
/// scene. A level would ask the BVH for brushes overlapping each polygon's
/// bounds instead.
pub(crate) fn insert_corners(polygons: &mut [SurfacePolygon], brushes: &[ConvexHull]) {
    let corners: Vec<DVec3> = brushes.iter().flat_map(|brush| brush.vertices.iter().copied()).collect();

    for polygon in polygons {
        let count = polygon.corners.len();
        let mut out = Vec::with_capacity(count);
        let mut uvs = Vec::with_capacity(count);
        for i in 0..count {
            let (a, b) = (polygon.corners[i], polygon.corners[(i + 1) % count]);
            let (uv_a, uv_b) = (polygon.uvs[i], polygon.uvs[(i + 1) % count]);
            out.push(a);
            uvs.push(uv_a);
            for (along, p) in corners_on_edge(a, b, &corners) {
                out.push(p);
                uvs.push(uv_a.lerp(uv_b, along));
            }
        }
        polygon.corners = out;
        polygon.uvs = uvs;
    }
}

/// Corners lying strictly inside the edge from `a` to `b`, ordered from `a`
/// to `b`, without duplicates, each with how far along the edge it lies,
/// from 0 at `a` to 1 at `b`. Each is inserted at its own exact position,
/// not projected onto the edge, so the neighbour that owns it and this
/// polygon agree on it bit for bit. Its UV comes from how far along it
/// lies, between the edge's ends' UVs, as the face's texture already runs
/// along the edge.
fn corners_on_edge(a: DVec3, b: DVec3, corners: &[DVec3]) -> Vec<(f64, DVec3)> {
    let edge = b - a;
    let length = edge.length();
    let direction = edge / length;

    let mut found: Vec<(f64, DVec3)> = corners
        .iter()
        .filter_map(|&p| {
            let along = (p - a).dot(direction);
            if along <= SAME_POINT || along >= length - SAME_POINT {
                return None;
            }
            let off_line = (p - a - direction * along).length();
            (off_line <= ON_EDGE).then_some((along, p))
        })
        .collect();
    found.sort_by(|x, y| x.0.total_cmp(&y.0));
    found.dedup_by(|x, y| x.1 == y.1);
    found.into_iter().map(|(along, p)| (along / length, p)).collect()
}
