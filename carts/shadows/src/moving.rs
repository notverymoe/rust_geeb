//! The moving light, a stress test: it follows a path through the scene,
//! circling the room or patrolling the mall (`scene::moving_light`). Each
//! tick it moves, the shadow volume of every brush its reach takes in is
//! rebuilt and written into its own slot. The cost is logged every
//! [`REPORT_PERIOD`].

use crate::scene;
use crate::shadow::PointLight;
use geeb::time::{Duration, Instant};

/// How fast the light moves along its path, in radians a second.
const ORBIT_SPEED: f64 = 0.4;

/// How many laps every scene's path repeats after. The room's light bobs 2.3
/// times a lap, so it takes ten to come back to where it started.
pub(crate) const LAPS: f64 = 10.0;

/// How often the rebuild cost is logged.
const REPORT_PERIOD: Duration = Duration::from_secs(2);

/// The moving light's place on its path, and its rebuild cost since the
/// last report.
pub(crate) struct MovingLight {
    /// Its index among the cart's lights.
    pub(crate) index: usize,
    /// How far along its path it is, in radians.
    phase: f64,
    /// Time spent rebuilding and writing volumes since the last report.
    spent: Duration,
    /// Rebuilds since the last report.
    rebuilds: u32,
    /// Volumes the last rebuild produced.
    volumes: usize,
    /// When the last report was logged.
    reported: Instant,
}

impl MovingLight {
    /// The moving light at the start of its path, as light `index`.
    pub(crate) fn new(index: usize) -> Self {
        Self { index, phase: 0.0, spent: Duration::ZERO, rebuilds: 0, volumes: 0, reported: Instant::now() }
    }

    /// The light where it is now.
    pub(crate) fn light(&self) -> PointLight {
        scene::active().moving_light(self.phase)
    }

    /// Moves the light on by `dt` seconds, and returns whether it moved.
    pub(crate) fn advance(&mut self, dt: f64) -> bool {
        if dt <= 0.0 {
            return false;
        }
        self.phase = (self.phase + ORBIT_SPEED * dt).rem_euclid(LAPS * std::f64::consts::TAU);
        true
    }

    /// Records one rebuild, which took `spent` and produced `volumes`
    /// volumes, and logs the average once [`REPORT_PERIOD`] has passed.
    pub(crate) fn record(&mut self, spent: Duration, volumes: usize) {
        self.spent += spent;
        self.rebuilds += 1;
        self.volumes = volumes;
        if self.reported.elapsed() >= REPORT_PERIOD {
            let average = self.spent / self.rebuilds;
            log::info!(
                "shadows: moving light rebuilt {} volumes {} times, {:.3} ms each on average",
                self.volumes,
                self.rebuilds,
                average.as_secs_f64() * 1e3,
            );
            self.spent = Duration::ZERO;
            self.rebuilds = 0;
            self.reported = Instant::now();
        }
    }
}
