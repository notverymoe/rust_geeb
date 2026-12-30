//! Trash balls out of their piles: the one held in front of the view, and
//! those falling once let go. A ball falls straight down under gravity
//! until it meets the floor or a pile's surface, then joins a pile.
//!
//! Falling moves by the clearance, the least of the ball's height over the
//! floor and every pile's field at its centre, less its radius. The field
//! never overstates the distance to a pile's surface, so a ball moving no
//! further than that can't pass into one, however long the frame: the same
//! conservative advancement the shadow test marches by. A ball meets
//! nothing else; brushes don't stop it.
//!
//! Out of a pile, a ball is drawn as an instance of one unit sphere
//! ([`unit_mesh`]), textured in its own frame so its texture turns with it.
//! *Instancing* draws one mesh many times in one draw, each copy reading
//! its own record, here a centre and radius, from a second vertex buffer
//! that advances once per copy rather than once per vertex. A ball takes
//! light and shadow but casts none.

use crate::geometry::surface::{Layer, Vertex};
use crate::piles::Pile;
use glam::{DVec3, DVec4};

/// Downward acceleration, in metres per second squared.
const GRAVITY: f64 = 9.81;

/// A ball this close to the floor or a pile has landed, in metres.
const CONTACT: f64 = 1e-3;

/// Steps of the clearance a frame's fall may take, at most.
const FALL_STEPS: usize = 32;

/// Rings and segments of a ball's mesh.
const RINGS: usize = 12;
const SEGMENTS: usize = 24;

/// A falling ball.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ball {
    pub(crate) centre: DVec3,
    pub(crate) radius: f64,
    /// Downward speed, in metres per second.
    speed: f64,
}

impl Ball {
    /// A ball let go at `centre`, still.
    pub(crate) const fn new(centre: DVec3, radius: f64) -> Self {
        Self { centre, radius, speed: 0.0 }
    }

    /// The ball as a pile's sphere.
    pub(crate) const fn sphere(&self) -> DVec4 {
        DVec4::new(self.centre.x, self.centre.y, self.centre.z, self.radius)
    }

    /// Falls for `dt` seconds onto the floor at height `floor` or `piles`.
    /// Returns whether it landed, resting on what it met. A ball let go
    /// inside a pile lands where it is; one let go below the floor lands on
    /// it.
    pub(crate) fn fall(&mut self, dt: f64, floor: f64, piles: &[Pile]) -> bool {
        self.centre.z = self.centre.z.max(floor + self.radius);
        self.speed += GRAVITY * dt;
        let mut remaining = self.speed * dt;
        for _ in 0..FALL_STEPS {
            let clear = clearance(self.centre, self.radius, floor, piles);
            if clear < CONTACT {
                return true;
            }
            let step = clear.min(remaining);
            self.centre.z -= step;
            remaining -= step;
            if remaining <= 0.0 {
                return false;
            }
        }
        false
    }

    /// The pile a landed ball joins: the one whose surface is nearest, if
    /// within its blend radius and short of `capacity` spheres; `None` for
    /// a pile of its own.
    pub(crate) fn pile_to_join(&self, piles: &[Pile], capacity: usize) -> Option<usize> {
        piles
            .iter()
            .enumerate()
            .filter(|(_, pile)| !pile.spheres.is_empty() && pile.spheres.len() < capacity)
            .map(|(index, pile)| (index, pile.field(self.centre) - self.radius, pile.k))
            .filter(|&(_, gap, k)| gap <= k)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, ..)| index)
    }
}

/// How far a ball at `centre` of `radius` is from the floor at `floor` and
/// from every pile's surface: never more than the true distance.
fn clearance(centre: DVec3, radius: f64, floor: f64, piles: &[Pile]) -> f64 {
    piles
        .iter()
        .filter(|pile| !pile.spheres.is_empty())
        .map(|pile| pile.field(centre) - radius)
        .fold(centre.z - radius - floor, f64::min)
}

/// The unit sphere's mesh, which every ball draws, scaled and moved:
/// rings of latitude and segments of longitude, as triangles wound
/// counter-clockwise from outside. No UVs: balls are textured by
/// projection, in their own frames.
pub(crate) fn unit_mesh() -> Vec<Vertex> {
    let point = |ring: usize, segment: usize| {
        let polar = std::f64::consts::PI * ring as f64 / RINGS as f64;
        let azimuth = std::f64::consts::TAU * segment as f64 / SEGMENTS as f64;
        DVec3::new(polar.sin() * azimuth.cos(), polar.sin() * azimuth.sin(), polar.cos())
    };
    let mut vertices = Vec::with_capacity(RINGS * SEGMENTS * 6);
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let [a, b, c, d] = [(ring, segment), (ring + 1, segment), (ring + 1, segment + 1), (ring, segment + 1)]
                .map(|(r, s)| point(r, s));
            // Each pole's ring of quads is a fan: its pole-side triangle has
            // no area.
            let triangles = match ring {
                0 => vec![[a, b, c]],
                r if r == RINGS - 1 => vec![[a, b, d]],
                _ => vec![[a, b, c], [a, c, d]],
            };
            for unit in triangles.into_iter().flatten() {
                let unit = unit.as_vec3().to_array();
                vertices.push(Vertex {
                    position: unit,
                    normal: unit,
                    uv: [0.0; 2],
                    edge: [1.0, 0.5],
                    layer: Layer::Rubber,
                });
            }
        }
    }
    vertices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pile() -> Pile {
        Pile::new(vec![DVec4::new(0.0, 0.0, 0.5, 0.5)], 0.25)
    }

    #[test]
    fn a_ball_falls_onto_the_floor() {
        let mut ball = Ball::new(DVec3::new(5.0, 5.0, 3.0), 0.3);
        let mut steps = 0;
        while !ball.fall(1.0 / 60.0, 0.0, &[pile()]) {
            steps += 1;
            assert!(steps < 600, "still falling at {}", ball.centre);
        }
        assert!((ball.centre.z - 0.3).abs() < CONTACT * 2.0, "rests at {}", ball.centre);
        // From 2.7 m: about 0.74 s, and so about 44 frames.
        assert!((40..50).contains(&steps), "{steps} frames to fall");
    }

    /// One long frame lands the ball on the pile, not through it.
    #[test]
    fn a_ball_lands_on_a_pile_in_one_long_frame() {
        let piles = [pile()];
        let mut ball = Ball::new(DVec3::new(0.2, 0.0, 4.0), 0.2);
        assert!(ball.fall(5.0, 0.0, &piles), "landed");
        let gap = piles[0].field(ball.centre) - ball.radius;
        assert!((0.0..CONTACT).contains(&gap), "rests {gap} m off the pile");
        assert_eq!(ball.pile_to_join(&piles, 256), Some(0));
    }

    #[test]
    fn a_ball_far_from_every_pile_starts_its_own() {
        let mut ball = Ball::new(DVec3::new(4.0, 0.0, 2.0), 0.2);
        let piles = [pile()];
        while !ball.fall(0.1, 0.0, &piles) {}
        assert_eq!(ball.pile_to_join(&piles, 256), None);
        assert_eq!(ball.pile_to_join(&piles, 1), None, "a full pile takes no more");
    }

    #[test]
    fn a_ball_let_go_below_the_floor_lands_on_it() {
        let mut ball = Ball::new(DVec3::new(4.0, 0.0, -1.0), 0.2);
        assert!(ball.fall(0.0, 0.0, &[]));
        assert!((ball.centre.z - 0.2).abs() < 1e-12);
    }

    /// Closed, and wound so every triangle faces out.
    #[test]
    fn the_mesh_is_closed_and_faces_out() {
        let centre = DVec3::ZERO;
        let vertices = unit_mesh();
        let key = |v: &Vertex| v.position.map(|x| (x * 1e4).round() as i64);
        let mut edges = std::collections::HashMap::new();
        for triangle in vertices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| DVec3::from(triangle[i].position.map(f64::from)));
            assert!((b - a).cross(c - a).dot((a + b + c) / 3.0 - centre) > 0.0, "a triangle faces in");
            for i in 0..3 {
                *edges.entry((key(&triangle[i]), key(&triangle[(i + 1) % 3]))).or_insert(0) += 1;
            }
        }
        for (&(a, b), &count) in &edges {
            assert_eq!(count, 1);
            assert_eq!(edges.get(&(b, a)), Some(&1), "an edge without its twin");
        }
    }
}
