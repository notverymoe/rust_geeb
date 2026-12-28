//! The flashlight: a point light carried with the camera, switched on and
//! off from the controls. It moves every frame, so its volumes are the
//! GPU's, like the moving light's.
//!
//! It's held a little right of and below the eye, as a hand would hold it.
//! A light at the eye itself throws every shadow straight away from the
//! viewer, where the volumes' sides are edge-on and the shadows hide behind
//! their casters.

use super::PointLight;
use crate::camera::FlyCamera;
use crate::settings;
use glam::{DVec3, Vec3};

/// Where the light sits from the eye, in metres: right, then up.
const HELD_AT: (f64, f64) = (0.25, -0.2);

/// How far the light reaches, in metres; its box is a cube this far each
/// way.
const REACH: f64 = 10.0;

/// Its colour while on: a slightly warm white.
const COLOUR: Vec3 = Vec3::new(2.4, 2.3, 2.1);

/// The flashlight, at `index` in the cart's lights.
pub(crate) struct Flashlight {
    pub(crate) index: usize,
    pub(crate) on: bool,
}

impl Flashlight {
    /// Off, unless `SHADOWS_FLASHLIGHT` is set, for benchmarking and capture.
    pub(crate) fn new(index: usize) -> Self {
        Self { index, on: settings::get().flashlight }
    }

    /// The light, carried by `camera`. Dark while off, which the cart skips.
    pub(crate) fn light(&self, camera: &FlyCamera) -> PointLight {
        let forward = camera.forward();
        let right = forward.cross(DVec3::Z).normalize();
        let up = right.cross(forward);
        let position = camera.eye + right * HELD_AT.0 + up * HELD_AT.1;
        PointLight {
            position,
            box_min: position - REACH,
            box_max: position + REACH,
            colour: if self.on { COLOUR } else { Vec3::ZERO },
            reach: Some(REACH),
        }
    }
}
