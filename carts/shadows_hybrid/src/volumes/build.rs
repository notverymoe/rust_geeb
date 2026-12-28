//! The still volumes' build, once at load: a job for each still brush.
//!
//! It's most of the level build's work: 62 ms on one thread for the mall's
//! 4060 volumes. Each depends only on its own brush and light, so each still
//! brush gets a job, which builds the brush's volumes for every still light
//! and lays out their vertices. Natively the jobs share GEEB's worker
//! threads. On web they take turns between frames, each able to give way
//! after any volume.
//!
//! How large the volumes are is only known once they're built, so the
//! renderer makes room for them all at once, when the last job is in. Until
//! then the still lights stay dark: without its volumes, a light would shine
//! through walls.

use std::sync::Arc;

use geeb::{
    CartCtx,
    jobs::{JobSet, yield_if_due},
    time::{Duration, Instant},
};

use crate::geometry::hull::ConvexHull;
use crate::lights::PointLight;
use crate::renderer::VolumeVertices;
use crate::volumes::still::{ShadowVolume, shadow_volume};

/// A still brush's volume for a still light.
pub(crate) struct StillVolume {
    /// The light's index among the cart's lights.
    pub(crate) light: usize,
    /// The brush's index among the cart's brushes.
    pub(crate) brush: usize,
    pub(crate) volume: ShadowVolume,
    pub(crate) vertices: VolumeVertices,
}

/// What a job hands back.
struct Built {
    volumes: Vec<StillVolume>,
    /// The time spent building them.
    work: Duration,
    finished_at: Instant,
}

/// The build while it runs. Dropping it cancels its jobs.
pub(crate) struct StillBuild {
    /// A job for each still brush.
    jobs: JobSet<usize, Built>,
    volumes: Vec<StillVolume>,
    started_at: Instant,
    /// When the last job so far finished, which is before the tick that sees
    /// it.
    finished_at: Instant,
    /// The time spent building, over every job.
    work: Duration,
    ticks: u32,
}

impl StillBuild {
    /// Starts a job for each of `brushes`, which are the still ones, in the
    /// cart's order. `lights` are the still lights, with their indices.
    pub(crate) fn start(ctx: &CartCtx<'_>, brushes: &[Arc<ConvexHull>], lights: Vec<(usize, PointLight)>) -> Self {
        let started_at = Instant::now();
        let lights: Arc<[_]> = lights.into();
        let jobs = brushes.iter().enumerate().map(|(brush, hull)| {
            let (hull, lights) = (Arc::clone(hull), Arc::clone(&lights));
            (brush, ctx.spawn(move |_| async move { build(brush, &hull, &lights).await }))
        });
        Self {
            jobs: jobs.collect(),
            volumes: Vec::new(),
            started_at,
            finished_at: started_at,
            work: Duration::ZERO,
            ticks: 0,
        }
    }

    /// Takes what's finished since the last tick, and returns every volume
    /// once the last of them is in, ordered by brush and then light.
    pub(crate) fn tick(&mut self, ctx: &CartCtx<'_>) -> Option<Vec<StillVolume>> {
        self.ticks += 1;
        for (brush, result) in self.jobs.drain_ready(ctx.tick()) {
            match result {
                Ok(built) => {
                    self.volumes.extend(built.volumes);
                    self.work += built.work;
                    self.finished_at = self.finished_at.max(built.finished_at);
                }
                Err(error) => log::error!("shadows: brush {brush} has no still volumes: its job gave {error:?}"),
            }
        }
        if !self.jobs.is_empty() {
            return None;
        }
        let mut volumes = std::mem::take(&mut self.volumes);
        // They come in whatever order the jobs finished in.
        volumes.sort_unstable_by_key(|volume| (volume.brush, volume.light));
        log::info!(
            "shadows: {} still volumes built in {:.1} ms, from {:.1} ms of work, and seen after {} ticks",
            volumes.len(),
            (self.finished_at - self.started_at).as_secs_f64() * 1e3,
            self.work.as_secs_f64() * 1e3,
            self.ticks,
        );
        Some(volumes)
    }
}

/// Builds one brush's volumes for every light whose box it's in, and returns
/// them with the time that took.
async fn build(brush: usize, hull: &ConvexHull, lights: &[(usize, PointLight)]) -> Built {
    let (min, max) = hull.bounds();
    let mut volumes = Vec::new();
    let mut work = Duration::ZERO;
    for &(light, ref point) in lights.iter().filter(|(_, light)| light.overlaps(min, max)) {
        let started_at = Instant::now();
        if let Some(volume) = shadow_volume(hull, point) {
            let vertices = VolumeVertices::new(&volume);
            volumes.push(StillVolume { light, brush, volume, vertices });
        }
        work += started_at.elapsed();
        yield_if_due().await;
    }
    Built { volumes, work, finished_at: Instant::now() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::Scene;

    /// A brush's job gives the volumes its lights cast, each under its own
    /// light's index, and leaves out the lights it's nowhere near.
    #[test]
    fn a_job_builds_every_volume_its_brush_casts() {
        // The indices a cart gives them needn't start at 0.
        let lights: Vec<_> = (3..).zip(Scene::Room.lights()).collect();
        let mut total = 0;
        for (brush, hull) in Scene::Room.brushes().iter().enumerate() {
            let built = pollster::block_on(build(brush, hull, &lights)).volumes;
            let mut expected = lights.iter().filter_map(|(index, light)| Some((*index, shadow_volume(hull, light)?)));
            for volume in &built {
                let (light, found) = expected.next().expect("no more volumes than the brush casts");
                assert_eq!((volume.light, volume.brush), (light, brush));
                assert_eq!(volume.volume.hull.vertices, found.hull.vertices);
            }
            assert!(expected.next().is_none(), "brush {brush} lacks a volume");
            total += built.len();
        }
        assert!(total > 0, "nothing casts a shadow");
    }
}
