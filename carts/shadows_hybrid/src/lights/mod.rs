//! Point lights, each bounded by a box, and the three that change as the
//! cart runs.
//!
//! Every light is a point with a colour, a box and a falloff. How much of
//! it reaches a surface (`fs_shade` in `renderer/deferred.wgsl`) is its
//! colour times two factors:
//!
//! - **The angle:** light spreads thinner on a surface it strikes at a
//!   slant, by the cosine of the angle between the surface's normal and the
//!   direction to the light (Lambert's law). A surface facing away gets
//!   none.
//! - **The falloff:** it fades smoothly with distance, to zero at the
//!   light's reach, so past it the light can be ignored altogether.
//!
//! The box is what makes shadow volumes affordable: a light lights nothing
//! outside it, so a still volume stops at its box, and the screen
//! rectangle the box covers bounds every pass the light takes.
//!
//! The scene's lamps never change. Three lights do, each kept at a fixed
//! index in the cart's list:
//!
//! - [`lightning::Lightning`] flashes now and then: only its colour
//!   changes, so its volumes are built once, like a lamp's.
//! - [`moving::MovingLight`] follows a path through the scene, a stress
//!   test whose box only its own reach cuts down.
//! - [`flashlight::Flashlight`] is carried with the camera.
//!
//! The moving light and the flashlight move every frame, so every volume
//! they need is extruded on the GPU (`volumes::extrude`).

pub(crate) mod flashlight;
pub(crate) mod lightning;
pub(crate) mod moving;

use glam::{DVec3, Vec3};

/// A point light whose influence is bounded by an axis-aligned box.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PointLight {
    pub(crate) position: DVec3,
    pub(crate) box_min: DVec3,
    pub(crate) box_max: DVec3,
    /// Linear BT.709; zero for a light that's off, which the cart skips.
    pub(crate) colour: Vec3,
    /// Where the light's falloff reaches zero, or `None` for the box's
    /// largest half extent. A distant light shining into a small box needs
    /// a reach longer than the box.
    pub(crate) reach: Option<f64>,
}

impl PointLight {
    /// The distance at which the light's falloff reaches zero.
    pub(crate) fn falloff_radius(&self) -> f64 {
        self.reach.unwrap_or_else(|| ((self.box_max - self.box_min) * 0.5).max_element())
    }

    /// The light with its box cut down to where it can light anything: the
    /// scene's bounds, `scene`, and the box around its falloff's reach. Its
    /// reach is pinned first, as by default it follows the box.
    ///
    /// Everything a light does stays inside its box: the screen rectangle
    /// its passes are clipped to, the brushes that cast for it, and how far
    /// their volumes reach. Outside the scene there is nothing to light,
    /// and past the reach the light is zero, so the cut changes no pixel
    /// and shrinks all three. The box may no longer hold the light, and
    /// nothing needs it to.
    pub(crate) fn fitted(self, scene: (DVec3, DVec3)) -> Self {
        let reach = self.falloff_radius();
        Self {
            box_min: self.box_min.max(scene.0).max(self.position - reach),
            box_max: self.box_max.min(scene.1).min(self.position + reach),
            reach: Some(reach),
            ..self
        }
    }

    /// Whether the light's box meets the box from `min` to `max`.
    pub(crate) fn overlaps(&self, min: DVec3, max: DVec3) -> bool {
        min.cmple(self.box_max).all() && max.cmpge(self.box_min).all()
    }
}
