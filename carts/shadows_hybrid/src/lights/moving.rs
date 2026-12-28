//! The moving light, a stress test: it follows a path through the scene,
//! circling the room or patrolling the mall and the piles room
//! ([`Scene::moving_light`](crate::scenes::Scene::moving_light)), with a box
//! holding every brush. Fitting cuts the box to the light's reach, which still
//! leaves most of the room's brushes casting into it. Its volumes are built
//! on the GPU every frame, and every light is written to the GPU each frame
//! anyway, so moving costs the CPU nothing; it's there to show the volumes
//! following it, and as the largest light's worth of fill.

use super::PointLight;
use crate::scenes;

/// How fast the light moves along its path, in radians a second.
const ORBIT_SPEED: f64 = 0.4;

/// How many laps every scene's path repeats after. The room's light bobs 2.3
/// times a lap, so it takes ten to come back to where it started.
pub(crate) const LAPS: f64 = 10.0;

/// The moving light's place on its path.
pub(crate) struct MovingLight {
    /// Its index among the cart's lights.
    pub(crate) index: usize,
    /// How far along its path it is, in radians.
    phase: f64,
}

impl MovingLight {
    /// The moving light at the start of its path, as light `index`.
    pub(crate) const fn new(index: usize) -> Self {
        Self { index, phase: 0.0 }
    }

    /// The light where it is now.
    pub(crate) fn light(&self) -> PointLight {
        scenes::active().moving_light(self.phase)
    }

    /// Moves the light on by `dt` seconds, and returns whether it moved.
    pub(crate) fn advance(&mut self, dt: f64) -> bool {
        if dt <= 0.0 {
            return false;
        }
        self.phase = (self.phase + ORBIT_SPEED * dt).rem_euclid(LAPS * std::f64::consts::TAU);
        true
    }
}
