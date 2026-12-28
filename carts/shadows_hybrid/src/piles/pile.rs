//! One trash pile: its spheres, and the distance field of the sheet draped
//! over them.
//!
//! Each sphere's solid is the sphere and the cone hanging from it at
//! `SLOPE`, tangent to it, down to the pile's base, a little below its
//! lowest sphere. So the pile has no overhangs, as a heap shouldn't. The
//! field at a point is:
//!
//! 1. Each solid's exact distance. A solid is convex, so that's the
//!    sphere's distance on the cap's side of the circle where the cone
//!    touches it, and the cone's beyond.
//! 2. The quadratic smooth minimum of the two smallest,
//!    `smin(d1, d2, k)`, which fills the creases between neighbouring
//!    solids with a fillet about `k` wide. A plain minimum unites two
//!    shapes with a sharp crease where they meet; the smooth one rounds it,
//!    taking a little less than the minimum wherever the two distances are
//!    within `k` of each other, which is near where the shapes meet.
//! 3. Clipped at the base, `max(f, base - z)`, so the sheet's skirt stops
//!    under whatever the pile rests on.
//!
//! What every use of the field rests on:
//!
//! - **It never overstates the distance to the surface.** Each solid's
//!   distance is exact, the smooth minimum is at most the plain one, and
//!   the clip is a maximum of two such fields. So a step as long as the
//!   field's value can't pass through the surface: the shadow test, the
//!   picking ray and a falling ball all move that way.
//! - **It's 1-Lipschitz:** it changes by no more than the distance moved,
//!   as a true distance does, so a value read at one point bounds it near
//!   there, which the baked texture's interpolation leans on.
//! - **It doesn't depend on the spheres' order,** so adding or removing one
//!   changes the surface only within about `k` of it.
//! - **It holds every sphere:** the solids do, and the smooth minimum and
//!   the clip only grow it.

use glam::{DVec2, DVec3, DVec4};

/// The steepest a sheet hangs, as rise over run. `DRAPE_SLOPE` in
/// `renderer/deferred.wgsl` matches it.
pub(crate) const SLOPE: f64 = 1.2;

/// How far below its lowest sphere a sheet hangs, in metres: more than two
/// cells of the mesh, so the rim and the mesh's rounding of it stay under
/// whatever the pile rests on. At the sphere's bottom, a ball alone on the
/// floor showed a lifted rim and the shadowed floor under it.
const SHEET_DEPTH: f64 = 0.15;

/// How close to the surface the picking ray's march counts as a hit, in
/// metres.
const RAY_HIT: f64 = 1e-5;

/// The most steps the picking ray's march takes.
const RAY_STEPS: usize = 512;

/// The quadratic polynomial smooth minimum of `a` and `b`: at most their
/// minimum, and at least that less `k / 4`, reached where they're equal.
/// `smin` in `renderer/deferred.wgsl` is the same.
pub(crate) fn smin(a: f64, b: f64, k: f64) -> f64 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// One pile: its spheres, as (centre, radius), and its blend radius.
#[derive(Clone)]
pub(crate) struct Pile {
    pub(crate) spheres: Vec<DVec4>,
    /// The blend radius: how wide the fillets between solids are.
    pub(crate) k: f64,
    /// The largest `|f|` found on the render mesh, at its vertices, its
    /// triangles' centroids and its edges' midpoints: how far the mesh can
    /// lie from the surface that casts. Set by [`mesh`](Self::mesh).
    pub(crate) surface_eps: f64,
}

/// A ray's hit on a pile.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    /// Distance along the ray.
    pub(crate) t: f64,
    /// The surface's outward normal there.
    pub(crate) normal: DVec3,
}

impl Pile {
    pub(crate) const fn new(spheres: Vec<DVec4>, k: f64) -> Self {
        Self { spheres, k, surface_eps: 0.0 }
    }

    /// The distance from `p` to `sphere`'s solid: the sphere and the cone
    /// hanging from it.
    fn solid_distance(p: DVec3, sphere: DVec4) -> f64 {
        // Across the axis and up from the centre. The cone's side touches
        // the sphere where its outward normal is `n`, and runs on along `t`.
        let q = DVec2::new((p.truncate() - sphere.truncate().truncate()).length(), p.z - sphere.z);
        let lift = SLOPE.hypot(1.0);
        let n = DVec2::new(SLOPE, 1.0) / lift;
        let t = DVec2::new(1.0, -SLOPE) / lift;
        if q.dot(t) > 0.0 { q.dot(n) - sphere.w } else { q.length() - sphere.w }
    }

    /// Where the sheet stops: `SHEET_DEPTH` below the bottom of the lowest
    /// sphere; 0 with none.
    pub(crate) fn base(&self) -> f64 {
        self.spheres.iter().map(|s| s.z - s.w - SHEET_DEPTH).reduce(f64::min).unwrap_or(0.0)
    }

    /// The field at `p`: negative inside the pile, positive outside.
    pub(crate) fn field(&self, p: DVec3) -> f64 {
        let (mut a, mut b) = (f64::INFINITY, f64::INFINITY);
        for sphere in &self.spheres {
            let d = Self::solid_distance(p, *sphere);
            b = b.min(a.max(d));
            a = a.min(d);
        }
        let f = if b.is_infinite() { a } else { smin(a, b, self.k) };
        f.max(self.base() - p.z)
    }

    /// The field's gradient at `p`, which is the surface's normal there, by
    /// central differences: the sheet's normals aren't worth deriving.
    pub(crate) fn gradient(&self, p: DVec3) -> DVec3 {
        let h = 1e-5;
        let axis = |unit: DVec3| (self.field(p + unit * h) - self.field(p - unit * h)) / (2.0 * h);
        DVec3::new(axis(DVec3::X), axis(DVec3::Y), axis(DVec3::Z))
    }

    /// The bounds of every solid grown by `grow`, as `(min, max)`, or
    /// `None` with no sphere. A cone reaches the base where its depth below
    /// its apex, over the slope, is its radius.
    pub(crate) fn bounds(&self, grow: f64) -> Option<(DVec3, DVec3)> {
        let base = self.base();
        let lift = SLOPE.hypot(1.0);
        self.spheres.iter().fold(None, |bounds, sphere| {
            let reach = (sphere.z + sphere.w * lift - base) / SLOPE + grow;
            let lo = DVec3::new(sphere.x - reach, sphere.y - reach, base - grow);
            let hi = DVec3::new(sphere.x + reach, sphere.y + reach, sphere.z + sphere.w + grow);
            Some(bounds.map_or((lo, hi), |(min, max): (DVec3, DVec3)| (min.min(lo), max.max(hi))))
        })
    }

    /// The nearest hit of the ray from `origin` along unit `direction` on
    /// the surface, sphere-traced from where it enters the bounds: each
    /// step as long as the field, which can't pass the surface. Blending
    /// lifts the surface past the solids by up to a quarter of `k`.
    pub(crate) fn raycast(&self, origin: DVec3, direction: DVec3) -> Option<Hit> {
        let (lo, hi) = self.bounds(self.k * 0.25)?;
        let inverse = direction.recip();
        let (a, b) = ((lo - origin) * inverse, (hi - origin) * inverse);
        let (near, far) = (a.min(b).max_element().max(0.0), a.max(b).min_element());
        let mut t = near;
        for _ in 0..RAY_STEPS {
            if t > far {
                return None;
            }
            let f = self.field(origin + direction * t);
            if f < RAY_HIT {
                let normal = self.gradient(origin + direction * t).normalize_or(DVec3::Z);
                return Some(Hit { t, normal });
            }
            t += f;
        }
        None
    }

    /// Removes the sphere whose surface lies nearest `point` and returns
    /// it, if there is one.
    pub(crate) fn remove_nearest(&mut self, point: DVec3) -> Option<DVec4> {
        let nearest = self
            .spheres
            .iter()
            .enumerate()
            .map(|(index, sphere)| (index, ((point - sphere.truncate()).length() - sphere.w).abs()))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        nearest.map(|(index, _)| self.spheres.swap_remove(index))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Two spheres in one place blend to a surface `k` / 4 past both, and a
    /// level ray through that bulge hits it.
    #[test]
    fn a_ray_hits_the_bulge_above_the_solids() {
        let sphere = DVec4::new(0.0, 0.0, 0.5, 0.5);
        let pile = Pile::new(vec![sphere, sphere], 0.25);
        let (_, top) = pile.bounds(0.0).expect("two spheres");
        let origin = DVec3::new(-5.0, 0.0, top.z + 0.03);
        assert!(pile.raycast(origin, DVec3::X).is_some());
    }

    /// Four spheres, overlapping and stacked, as a small heap.
    pub(in crate::piles) fn pile() -> Pile {
        let spheres = vec![
            DVec4::new(0.0, 0.0, 0.2, 0.5),
            DVec4::new(0.6, 0.1, 0.15, 0.4),
            DVec4::new(0.2, 0.55, 0.1, 0.35),
            DVec4::new(0.3, 0.25, 0.6, 0.3),
        ];
        Pile::new(spheres, 0.3)
    }

    /// A spread of points around the pile, the same each run.
    fn points() -> Vec<DVec3> {
        let mut state = 0x2545_f491_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            f64::from(state) / f64::from(u32::MAX) * 3.0 - 1.5
        };
        (0..500).map(|_| DVec3::new(next(), next(), next())).collect()
    }

    #[test]
    fn smin_lies_within_k_over_4_below_the_minimum() {
        for (a, b) in [(0.0, 0.0), (0.1, 0.3), (-0.2, 0.05), (1.0, 0.2), (0.5, 0.5)] {
            let k = 0.3;
            let s = smin(a, b, k);
            assert!(s <= a.min(b) + 1e-12 && s >= a.min(b) - k / 4.0 - 1e-12, "{a} {b} gave {s}");
        }
        assert_eq!(smin(0.0, 1.0, 0.3), 0.0, "distances further apart than k don't blend");
    }

    /// The pile holds every sphere: its field is never above the nearest
    /// sphere's distance.
    #[test]
    fn the_pile_holds_every_sphere() {
        let pile = pile();
        for p in points() {
            let raw = pile.spheres.iter().map(|s| (p - s.truncate()).length() - s.w).fold(f64::INFINITY, f64::min);
            assert!(pile.field(p) <= raw + 1e-12, "{p}: {} against {raw}", pile.field(p));
        }
    }

    /// Stepping by the field's value never passes the surface, and above the
    /// base the field never falls going up: no overhangs.
    #[test]
    fn the_field_is_1_lipschitz_and_has_no_overhangs() {
        let pile = pile();
        let points = points();
        for pair in points.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            let change = (pile.field(p) - pile.field(q)).abs();
            assert!(change <= (p - q).length() + 1e-9, "{p} to {q}: {change}");
        }
        // Inside, near the base, the distance to the base grows going up;
        // outside, above it, the field never falls going up.
        let base = pile.base();
        for p in points {
            let p = DVec3::new(p.x, p.y, p.z.max(base));
            let here = pile.field(p);
            if here > 0.0 {
                let up = pile.field(p + DVec3::Z * 0.01);
                assert!(up >= here - 1e-12, "the field falls going up from {p}");
            }
        }
    }

    #[test]
    fn the_field_doesnt_depend_on_sphere_order() {
        let pile = pile();
        let mut reversed = pile.clone();
        reversed.spheres.reverse();
        for p in points() {
            assert!((pile.field(p) - reversed.field(p)).abs() < 1e-12);
        }
    }

    /// Each solid is the sphere on its cap and the cone at its skirt: the
    /// field is the sphere's distance straight above a lone sphere, and the
    /// cone's out along its side.
    #[test]
    fn a_lone_solid_is_its_sphere_and_cone() {
        let pile = Pile::new(vec![DVec4::new(0.0, 0.0, 1.0, 0.5)], 0.3);
        assert!((pile.field(DVec3::new(0.0, 0.0, 2.0)) - 0.5).abs() < 1e-12);
        // On the cone's side, halfway down to the sphere's bottom at 0.5.
        let lift = SLOPE.hypot(1.0);
        let apex = 1.0 + 0.5 * lift;
        let on_side = DVec3::new((apex - 0.75) / SLOPE, 0.0, 0.75);
        assert!(pile.field(on_side).abs() < 1e-12);
        assert!(pile.field(DVec3::new(0.0, 0.0, 0.3)) > 0.0, "below the base is outside");
    }

    /// Picks and landings aim at the sheet: a ray lands on its surface.
    #[test]
    fn a_ray_lands_on_the_sheet() {
        let pile = pile();
        let origin = DVec3::new(0.9, 0.2, 3.0);
        let hit = pile.raycast(origin, -DVec3::Z).expect("the ray falls on the sheet's skirt");
        assert!(pile.field(origin - DVec3::Z * hit.t).abs() < 1e-4);
        assert!(hit.normal.z > 0.0, "the sheet faces up");
        assert!(pile.raycast(origin, DVec3::Z).is_none(), "nothing above");
    }

    /// Picking takes the sphere whose surface is nearest the hit.
    #[test]
    fn picking_removes_the_sphere_nearest_the_hit() {
        let mut pile = pile();
        let origin = DVec3::new(0.0, 0.0, 3.0);
        let hit = pile.raycast(origin, -DVec3::Z).expect("the ray falls on the pile");
        let point = origin - DVec3::Z * hit.t;
        assert_eq!(pile.remove_nearest(point), Some(DVec4::new(0.0, 0.0, 0.2, 0.5)), "hit the top sphere at {point}");
        assert_eq!(pile.spheres.len(), 3);
    }
}
