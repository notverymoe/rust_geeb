//! The scenes a run can show, chosen by `SHADOWS_SCENE`, each as the same
//! set of parts: brushes, movers, an enclosure, lamps, the lightning, the
//! moving light's path, trash piles and viewpoints.
//!
//! - [`room`], the default: a test room, each piece placed to show one
//!   behaviour of the shadow algorithm.
//! - [`mall`]: a mall of about 690 brushes and 48 lamps, where most lamps
//!   are hidden from most places, for scale and occlusion culling.
//! - [`piles`]: four trash piles, whose shadows meet the brushes' stencil
//!   shadows.
//!
//! World space is right-handed and Z-up, like TrenchBroom and Blender, so
//! map coordinates need only a scale, never a rotation. Every scene is
//! closed in by an enclosure, slabs that receive light but cast nothing:
//! there's no sky to see.

pub(crate) mod mall;
pub(crate) mod movers;
pub(crate) mod piles;
pub(crate) mod room;

use crate::camera::FlyCamera;
use crate::geometry::{hull::ConvexHull, surface::Layer};
use crate::lights::PointLight;
use crate::piles::Pile;
use crate::settings;
use glam::DVec3;
use movers::Mover;

/// Which scene a run shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scene {
    Room,
    Mall,
    Piles,
}

/// The scene this run shows, from `SHADOWS_SCENE`.
pub(crate) fn active() -> Scene {
    settings::get().scene
}

impl Scene {
    /// Places to jump the camera to, each named; the first is where the
    /// camera starts.
    pub(crate) fn viewpoints(self) -> Vec<(&'static str, FlyCamera)> {
        match self {
            Self::Room => room::viewpoints(),
            Self::Mall => mall::viewpoints(),
            Self::Piles => piles::viewpoints(),
        }
    }

    /// The brushes that stand still.
    pub(crate) fn brushes(self) -> Vec<ConvexHull> {
        match self {
            Self::Room => room::brushes(),
            Self::Mall => mall::brushes(),
            Self::Piles => piles::brushes(),
        }
    }

    /// What a face of one of the still brushes wears, by the brush's shape:
    /// carpet on the floors, brick for whatever stands taller than a door,
    /// and wood for the rest.
    pub(crate) fn layer(self, brush: &ConvexHull, normal: DVec3) -> Layer {
        let (min, max) = brush.bounds();
        let size = max - min;
        let is_slab = size.z < 1.5 && size.x.min(size.y) > 3.5;
        if is_slab && normal.z > 0.5 {
            Layer::Carpet
        } else if size.z > 3.5 || (self == Self::Room && room::is_brick(min, max)) {
            Layer::Brick
        } else {
            Layer::Wood
        }
    }

    /// The movers, whose brushes join the brushes from `first_brush` on.
    pub(crate) fn movers(self, first_brush: usize) -> Vec<Mover> {
        match self {
            Self::Room => room::movers(first_brush),
            Self::Mall => mall::movers(first_brush),
            Self::Piles => piles::movers(first_brush),
        }
    }

    /// The slabs closing the scene in, which receive light but cast nothing.
    pub(crate) fn enclosure(self) -> Vec<ConvexHull> {
        match self {
            Self::Room => room::enclosure(),
            Self::Mall => mall::enclosure(),
            Self::Piles => piles::enclosure(),
        }
    }

    /// The lamps, which never change.
    pub(crate) fn lights(self) -> Vec<PointLight> {
        match self {
            Self::Room => room::lights(),
            Self::Mall => mall::lights(),
            Self::Piles => piles::lights(),
        }
    }

    /// The lightning at full brightness.
    pub(crate) const fn lightning(self) -> PointLight {
        match self {
            Self::Room => room::lightning(),
            Self::Mall => mall::lightning(),
            Self::Piles => piles::lightning(),
        }
    }

    /// The moving light at `phase` radians along its path.
    pub(crate) fn moving_light(self, phase: f64) -> PointLight {
        match self {
            Self::Room => room::moving_light(phase),
            Self::Mall => mall::moving_light(phase),
            Self::Piles => piles::moving_light(phase),
        }
    }

    /// The trash piles: none but in the piles scene.
    pub(crate) fn piles(self) -> Vec<Pile> {
        match self {
            Self::Room | Self::Mall => Vec::new(),
            Self::Piles => piles::piles(),
        }
    }
}
