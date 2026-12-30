//! A pile's render mesh: surface nets over its field.
//!
//! Surface nets place one vertex in each grid cell the surface crosses and
//! join the cells around each grid edge it crosses into a quad. They're
//! simpler than marching cubes, have no ambiguous cases, and give evenly
//! shaped triangles; the price is that vertices sit near the surface rather
//! than on it, which [`Pile::surface_eps`] measures and the shadow test
//! allows for.

use super::Pile;
use crate::geometry::surface::{Layer, Vertex};
use glam::{DVec3, IVec3};

/// The twelve edges of a cell, as their ends' offsets from its lowest
/// corner.
const EDGES: [(IVec3, IVec3); 12] = [
    (IVec3::new(0, 0, 0), IVec3::new(1, 0, 0)),
    (IVec3::new(0, 1, 0), IVec3::new(1, 1, 0)),
    (IVec3::new(0, 0, 1), IVec3::new(1, 0, 1)),
    (IVec3::new(0, 1, 1), IVec3::new(1, 1, 1)),
    (IVec3::new(0, 0, 0), IVec3::new(0, 1, 0)),
    (IVec3::new(1, 0, 0), IVec3::new(1, 1, 0)),
    (IVec3::new(0, 0, 1), IVec3::new(0, 1, 1)),
    (IVec3::new(1, 0, 1), IVec3::new(1, 1, 1)),
    (IVec3::new(0, 0, 0), IVec3::new(0, 0, 1)),
    (IVec3::new(1, 0, 0), IVec3::new(1, 0, 1)),
    (IVec3::new(0, 1, 0), IVec3::new(0, 1, 1)),
    (IVec3::new(1, 1, 0), IVec3::new(1, 1, 1)),
];

impl Pile {
    /// The render mesh: surface nets over the field on a grid of `cell`
    /// metres, as triangles wound counter-clockwise from outside, with
    /// normals from the gradient. Records `surface_eps` from it.
    ///
    /// 1. Sample the field at every grid corner. The grid reaches a cell
    ///    past the solids grown by `k/4`, where the field is positive
    ///    everywhere, so the mesh is closed.
    /// 2. Give each cell whose corners differ in sign one vertex: the
    ///    average of the points where its edges cross zero, each found by
    ///    linear interpolation along the edge.
    /// 3. Give each grid edge that crosses zero a quad joining the four
    ///    cells around it, facing from its inside end to its outside one.
    /// 4. Measure how far the mesh lies from the surface, at vertices,
    ///    triangle centroids and edge midpoints.
    pub(crate) fn mesh(&mut self, cell: f64) -> Vec<Vertex> {
        let Some((lo, hi)) = self.bounds(self.k * 0.25 + cell) else {
            self.surface_eps = 0.0;
            return Vec::new();
        };
        let size = ((hi - lo) / cell).ceil().as_ivec3() + IVec3::ONE;
        let corner_index = |c: IVec3| (c.x + size.x * (c.y + size.y * c.z)) as usize;
        let corner_position = |c: IVec3| lo + c.as_dvec3() * cell;
        let mut values = vec![0.0; (size.x * size.y * size.z) as usize];
        for z in 0..size.z {
            for y in 0..size.y {
                for x in 0..size.x {
                    let c = IVec3::new(x, y, z);
                    values[corner_index(c)] = self.field(corner_position(c));
                }
            }
        }
        let value = |c: IVec3| values[corner_index(c)];

        // One vertex per cell the surface crosses.
        let cells = size - IVec3::ONE;
        let cell_index = |c: IVec3| (c.x + cells.x * (c.y + cells.y * c.z)) as usize;
        let mut vertex_of = vec![u32::MAX; (cells.x * cells.y * cells.z) as usize];
        let mut positions = Vec::new();
        for z in 0..cells.z {
            for y in 0..cells.y {
                for x in 0..cells.x {
                    let base = IVec3::new(x, y, z);
                    let mut sum = DVec3::ZERO;
                    let mut crossings = 0;
                    for (a, b) in EDGES {
                        let (va, vb) = (value(base + a), value(base + b));
                        if (va < 0.0) != (vb < 0.0) {
                            let t = va / (va - vb);
                            sum += corner_position(base + a).lerp(corner_position(base + b), t);
                            crossings += 1;
                        }
                    }
                    if crossings > 0 {
                        vertex_of[cell_index(base)] = positions.len() as u32;
                        positions.push(sum / f64::from(crossings));
                    }
                }
            }
        }

        // One quad per grid edge the surface crosses, between the four cells
        // around it. For an edge along axis `a`, the other two axes `b` and
        // `c` follow it cyclically, so seen from +a, b points right and c
        // up, and the cells taken in this order run counter-clockwise.
        let mut triangles = Vec::new();
        for axis in 0..3 {
            let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
            let unit = |i: usize| IVec3::from_array(std::array::from_fn(|j| i32::from(j == i)));
            let around = [IVec3::ZERO - unit(b) - unit(c), -unit(c), IVec3::ZERO, -unit(b)];
            for z in 0..size.z {
                for y in 0..size.y {
                    for x in 0..size.x {
                        let start = IVec3::new(x, y, z);
                        let end = start + unit(axis);
                        if end.cmpge(size).any() {
                            continue;
                        }
                        let (v0, v1) = (value(start), value(end));
                        if (v0 < 0.0) == (v1 < 0.0) {
                            continue;
                        }
                        let quad: Option<Vec<u32>> = around
                            .iter()
                            .map(|&offset| {
                                let cell = start + offset;
                                (cell.cmpge(IVec3::ZERO).all() && cell.cmplt(cells).all())
                                    .then(|| vertex_of[cell_index(cell)])
                                    .filter(|&v| v != u32::MAX)
                            })
                            .collect();
                        let Some(mut quad) = quad else {
                            continue;
                        };
                        // Facing +a when the inside is at the start.
                        if v0 >= 0.0 {
                            quad.reverse();
                        }
                        triangles.push([quad[0], quad[1], quad[2]]);
                        triangles.push([quad[0], quad[2], quad[3]]);
                    }
                }
            }
        }

        // How far the mesh lies from the surface: at vertices, centroids and
        // edge midpoints.
        let mut eps: f64 = 0.0;
        for &p in &positions {
            eps = eps.max(self.field(p).abs());
        }
        for &[a, b, c] in &triangles {
            let [pa, pb, pc] = [a, b, c].map(|v| positions[v as usize]);
            for p in [(pa + pb + pc) / 3.0, (pa + pb) / 2.0, (pb + pc) / 2.0, (pc + pa) / 2.0] {
                eps = eps.max(self.field(p).abs());
            }
        }
        self.surface_eps = eps;

        // Triangle soup for the G-buffer pass. No UVs: piles are textured by
        // projection, in world positions. No edge overlay.
        let normals: Vec<DVec3> = positions.iter().map(|&p| self.gradient(p).normalize_or(DVec3::Z)).collect();
        let mut vertices = Vec::with_capacity(triangles.len() * 3);
        for v in triangles.iter().flatten() {
            vertices.push(Vertex {
                position: positions[*v as usize].as_vec3().to_array(),
                normal: normals[*v as usize].as_vec3().to_array(),
                uv: [0.0; 2],
                edge: [1.0, 0.5],
                layer: Layer::Rubber,
            });
        }
        vertices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::piles::pile::tests::pile;

    /// Closed: every edge, as positions, is used by two triangles, once
    /// each way.
    fn assert_closed(vertices: &[Vertex]) {
        let key = |v: &Vertex| v.position.map(f32::to_bits);
        let mut edges = std::collections::HashMap::new();
        for triangle in vertices.as_chunks::<3>().0 {
            for i in 0..3 {
                *edges.entry((key(&triangle[i]), key(&triangle[(i + 1) % 3]))).or_insert(0) += 1;
            }
        }
        for (&(a, b), &count) in &edges {
            assert_eq!(count, 1, "an edge used {count} times one way");
            assert_eq!(edges.get(&(b, a)), Some(&1), "an edge without its twin");
        }
    }

    #[test]
    fn the_mesh_is_closed_and_its_bounds_hold_it() {
        let mut pile = pile();
        let vertices = pile.mesh(0.05);
        assert!(!vertices.is_empty());
        assert_closed(&vertices);
        let (lo, hi) = pile.bounds(0.0).expect("the pile has spheres");
        for v in &vertices {
            let p = DVec3::from(v.position.map(f64::from));
            assert!(p.cmpge(lo - 0.06).all() && p.cmple(hi + 0.06).all(), "{p} outside the bounds");
        }
    }

    /// The mesh lies within a cell of the surface, which it measures.
    #[test]
    fn the_mesh_lies_near_the_surface() {
        let mut pile = pile();
        let cell = 0.05;
        pile.mesh(cell);
        assert!(pile.surface_eps > 0.0 && pile.surface_eps < cell, "mesh error {} for {cell} cells", pile.surface_eps);
    }

    /// Triangles face out: their winding agrees with the field's gradient,
    /// away from the rim. At the rim the base clips the skirt in a crease,
    /// where a triangle's centroid can fall on the other side of it from
    /// most of the triangle.
    #[test]
    fn mesh_triangles_face_outward() {
        let cell = 0.05;
        let mut pile = pile();
        let vertices = pile.mesh(cell);
        let base = pile.base();
        let (mut tested, mut agree) = (0, 0);
        for triangle in vertices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(triangle[i].position.map(f64::from)));
            let centroid = (a + b + c) / 3.0;
            if centroid.z < base + cell {
                continue;
            }
            tested += 1;
            if (b - a).cross(c - a).dot(pile.gradient(centroid)) > 0.0 {
                agree += 1;
            }
        }
        assert!(tested > vertices.len() / 6, "most triangles are clear of the rim");
        assert_eq!(agree, tested, "every triangle faces along the gradient");
    }
}
