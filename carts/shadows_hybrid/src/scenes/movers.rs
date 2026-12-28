//! Movers: brushes that slide back and forth, like doors and lifts.
//!
//! A mover is a box that travels in a straight line between its rest place
//! and the far end, holding at each. Its brush is authored at rest, snapped
//! to the authoring grid like any other, and then only ever translated: it
//! is never rebuilt from planes or welded again, so its shape doesn't
//! wobble as it moves, and it's off the grid everywhere but at rest.
//!
//! Whenever it moves, the cart rewrites its surfaces, and its brush for the
//! GPU, which extrudes its shadow volume for every light (`move_mover` in
//! `cart/mod.rs`). Its surfaces skip the level build's T-junction step: their
//! edges slide past their neighbours' corners, so there is nothing fixed to
//! insert.

use crate::geometry::hull::ConvexHull;
use glam::DVec3;

/// A brush that slides between two places.
pub(crate) struct Mover {
    /// Its brush's index among the cart's brushes.
    pub(crate) brush: usize,
    /// Its brush at rest, as authored.
    rest: ConvexHull,
    /// How far it goes from rest to the far end.
    travel: DVec3,
    /// Seconds to go from one end to the other.
    move_time: f64,
    /// Seconds it holds at each end.
    hold: f64,
    /// Seconds into its cycle: hold at rest, go, hold at the far end, return.
    time: f64,
}

impl Mover {
    /// A mover at rest at the start of its cycle, as brush `brush`, a box
    /// from `min` to `max` at rest.
    pub(crate) fn new(brush: usize, (min, max): (DVec3, DVec3), travel: DVec3, move_time: f64, hold: f64) -> Self {
        Self { brush, rest: ConvexHull::authored_box(min, max), travel, move_time, hold, time: 0.0 }
    }

    /// Its brush where it is now.
    pub(crate) fn hull(&self) -> ConvexHull {
        self.rest.translated(self.offset())
    }

    /// The bounds of everywhere it goes, as `(min, max)`.
    pub(crate) fn extent(&self) -> (DVec3, DVec3) {
        let (min, max) = self.rest.bounds();
        (min.min(min + self.travel), max.max(max + self.travel))
    }

    /// How far it is from its rest place now. Its surfaces keep the UVs
    /// they have at rest by taking them this far back.
    pub(crate) fn offset(&self) -> DVec3 {
        self.travel * self.fraction()
    }

    /// Moves on by `dt` seconds, and returns whether it moved.
    pub(crate) fn advance(&mut self, dt: f64) -> bool {
        let before = self.fraction();
        self.time = (self.time + dt).rem_euclid(self.cycle());
        self.fraction().to_bits() != before.to_bits()
    }

    /// Its brush at every point of its cycle, `steps` of them, for tests.
    #[cfg(test)]
    pub(crate) fn path(&self, steps: u32) -> impl Iterator<Item = ConvexHull> + '_ {
        (0..=steps).map(move |i| self.rest.translated(self.travel * smoothstep(f64::from(i) / f64::from(steps))))
    }

    const fn cycle(&self) -> f64 {
        2.0 * (self.hold + self.move_time)
    }

    /// How far along its travel it is, from 0 at rest to 1 at the far end,
    /// eased so it starts and stops gently.
    fn fraction(&self) -> f64 {
        let t = self.time;
        let go = self.hold;
        let back = 2.0 * self.hold + self.move_time;
        let linear = if t < go {
            0.0
        } else if t < go + self.move_time {
            (t - go) / self.move_time
        } else if t < back {
            1.0
        } else {
            1.0 - (t - back) / self.move_time
        };
        smoothstep(linear.clamp(0.0, 1.0))
    }
}

fn smoothstep(x: f64) -> f64 {
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mover() -> Mover {
        Mover::new(0, (DVec3::ZERO, DVec3::ONE), DVec3::new(0.0, 2.0, 0.0), 1.0, 0.5)
    }

    /// It holds at rest, goes, holds at the far end, and comes back.
    #[test]
    fn a_cycle_goes_and_returns() {
        let mut mover = mover();
        assert!(!mover.advance(0.25), "moved while holding at rest");
        assert!(mover.advance(0.5));
        mover.advance(1.0);
        assert_eq!(mover.hull().bounds().0, DVec3::new(0.0, 2.0, 0.0));
        assert!(!mover.advance(0.25), "moved while holding at the far end");
        mover.advance(1.25);
        assert_eq!(mover.hull().bounds().0, DVec3::ZERO);
    }
}
