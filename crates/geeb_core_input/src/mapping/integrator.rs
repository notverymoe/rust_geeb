//! Tick-time integration: each tick's [`Controller`] built from the
//! tracker's state, with deadzones, the right analog's mode, and Cursor's
//! position.

use std::time::Duration;

use glam::DVec2;

use super::{per_input::PerInput, settings::Settings, tracker::Tracker};
use crate::{
    Controller, Modular,
    controller::{ControllerInput, Cursor, ModularMode},
};

#[cfg(test)]
mod tests;

/// The left stick's directions, north, east, south and west.
const LEFT_STICK: [ControllerInput; 4] = [
    ControllerInput::LAnalogStickNorth,
    ControllerInput::LAnalogStickEast,
    ControllerInput::LAnalogStickSouth,
    ControllerInput::LAnalogStickWest,
];

/// The right stick's directions, north, east, south and west.
const RIGHT_STICK: [ControllerInput; 4] = [
    ControllerInput::RAnalogStickNorth,
    ControllerInput::RAnalogStickEast,
    ControllerInput::RAnalogStickSouth,
    ControllerInput::RAnalogStickWest,
];

/// Builds each tick's [`Controller`], keeping what lasts between ticks: the
/// right analog's mode and Cursor's position.
#[derive(Debug, Clone, PartialEq)]
pub struct Integrator {
    mode: ModularMode,
    /// Cursor's position in NDC, so it keeps its relative spot when the
    /// framebuffer changes size.
    cursor: DVec2,
    settings: Settings,
}

impl Integrator {
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self { mode: ModularMode::default(), cursor: DVec2::ZERO, settings }
    }

    /// Requests the right analog's mode, from the next snapshot. Every
    /// request centres Cursor, even while already in Cursor.
    pub const fn request_mode(&mut self, mode: ModularMode) {
        self.mode = mode;
        self.cursor = DVec2::ZERO;
    }

    /// Builds this tick's snapshot from `tracker`, spending its edge counts
    /// and mouse motion.
    pub fn integrate(&mut self, tracker: &mut Tracker, dt: Duration, framebuffer: DVec2) -> Controller {
        let settings = self.settings;
        let mut controller = Controller { r_analog: Modular::empty(self.mode), ..Controller::default() };

        // Analog
        let magnitude = tracker.magnitudes();
        controller.l_trigger.value = settings.l_trigger.rescale(magnitude[ControllerInput::LTrigger]) as f32;
        controller.r_trigger.value = settings.r_trigger.rescale(magnitude[ControllerInput::RTrigger]) as f32;

        // Digital
        for input in ControllerInput::ALL {
            controller.update_digital(input, tracker.take_digital(input));
        }

        // Sticks
        controller.l_analog.value = settings.l_stick.radial(stick(&magnitude, LEFT_STICK)).as_vec2();

        let right = settings.r_stick.radial(stick(&magnitude, RIGHT_STICK));
        let motion = tracker.take_motion(); // in every mode, so a swap never releases saved-up motion
        let dt = dt.as_secs_f64();
        match &mut controller.r_analog {
            Modular::Stick(axis) => axis.value = right.as_vec2(),
            Modular::Tilt(tilt) => *tilt = settings.tilt.look(right, motion, dt).as_vec2(),
            Modular::Cursor(cursor) => {
                let moved = settings.cursor.moved(right, motion, dt);
                self.cursor =
                    (self.cursor + moved * DVec2::new(2.0, -2.0) / framebuffer).clamp(DVec2::NEG_ONE, DVec2::ONE);
                *cursor = Cursor::from_ndc(self.cursor, framebuffer);
            }
        }

        controller
    }
}

/// A stick's raw vector from its directions' magnitudes, before its
/// deadzone: east less west, and north less south.
fn stick(magnitude: &PerInput<f64>, [north, east, south, west]: [ControllerInput; 4]) -> DVec2 {
    DVec2::new(magnitude[east] - magnitude[west], magnitude[north] - magnitude[south])
}
