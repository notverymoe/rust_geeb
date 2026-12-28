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

#[cfg(test)]
mod tests {
    //! Tests for [`Integrator`]: the snapshot's digital state, deadzones,
    //! sticks, triggers, and the right analog's modes.
    //!
    //! Input goes through the default layout, so these check the real bindings
    //! as well as the arithmetic.

    use glam::Vec2;

    use super::*;
    use crate::{
        Digital,
        backend::{BackendEvent, GamepadId, GamepadInput, KeyboardInput, MouseInput},
        mapping::{
            bindings::{Binding, BindingKey},
            device::SourceKey,
            layout,
            settings::{CursorSettings, DeadzoneSettings, TiltSettings},
        },
    };

    /// One tick of a 60 Hz game.
    const TICK: Duration = Duration::from_micros(16_667);

    /// A small framebuffer, as a low-resolution cart would use.
    const FRAMEBUFFER: DVec2 = DVec2::new(320.0, 240.0);

    /// A tracker and integrator fed through the default layout, with the
    /// latest snapshot.
    struct Rig {
        tracker: Tracker,
        integrator: Integrator,
        controller: Controller,
    }

    impl Rig {
        fn new() -> Self {
            Self::with_settings(Settings::DEFAULT)
        }

        fn with_settings(settings: Settings) -> Self {
            Self {
                tracker: Tracker::default(),
                integrator: Integrator::new(settings),
                controller: Controller::default(),
            }
        }

        /// Feeds one input event through the default layout, as the mapping
        /// does while focused with no filter.
        fn send(&mut self, event: BackendEvent) {
            let (source, value) = SourceKey::from_event(&event).expect("an input event");
            match source.motion(value) {
                Some(delta) => self.tracker.add_motion(delta),
                None => self.tracker.update(source, default_binding(source.binding_key()), value),
            }
        }

        fn pad(&mut self, input: GamepadInput, value: f64) {
            self.send(BackendEvent::gamepad_input(input, value, GamepadId::new(0)));
        }

        fn key(&mut self, key: KeyboardInput, down: bool) {
            self.send(BackendEvent::keyboard_input_key(key, down));
        }

        fn move_mouse(&mut self, x: f64, y: f64) {
            self.send(BackendEvent::mouse_input(MouseInput::MoveX, x));
            self.send(BackendEvent::mouse_input(MouseInput::MoveY, y));
        }

        fn tick(&mut self) {
            self.tick_at(FRAMEBUFFER);
        }

        fn tick_at(&mut self, framebuffer: DVec2) {
            self.controller = self.integrator.integrate(&mut self.tracker, TICK, framebuffer);
        }

        #[track_caller]
        fn cursor(&self) -> Cursor {
            self.controller.r_analog.cursor().expect("Cursor mode")
        }
    }

    /// The default layout's binding for `key`.
    #[track_caller]
    fn default_binding(key: BindingKey) -> Binding {
        layout::DEFAULT
            .iter()
            .find(|(source, _)| *source == key)
            .map(|(_, binding)| *binding)
            .expect("a default binding")
    }

    /// Asserts that two vectors agree to within rounding.
    #[track_caller]
    fn assert_near(actual: Vec2, expected: Vec2) {
        assert!((actual - expected).length() < 1e-5, "{actual} is not near {expected}");
    }

    // Digital.

    #[test]
    fn snapshot_reports_a_tap_between_ticks() {
        let mut rig = Rig::new();
        rig.key(KeyboardInput::Digit1, true);
        rig.key(KeyboardInput::Digit1, false);
        rig.tick();
        assert_eq!(rig.controller.dir.north, Digital { down: false, presses: 1, releases: 1 });
    }

    #[test]
    fn snapshot_zeroes_counts_and_keeps_what_is_held() {
        let mut rig = Rig::new();
        rig.key(KeyboardInput::Digit1, true);
        rig.tick();
        assert_eq!(rig.controller.dir.north, Digital { down: true, presses: 1, releases: 0 });

        rig.tick();
        assert_eq!(rig.controller.dir.north, Digital { down: true, presses: 0, releases: 0 }, "still held");
        assert_eq!(rig.tracker.counts(ControllerInput::DirNorth), (1, 0, 0), "holders are kept");
    }

    #[test]
    fn right_stick_directions_appear_in_stick_mode_without_a_burst() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::RightStickX, 1.0);
        rig.tick();
        assert!(rig.controller.r_analog.tilt().is_some(), "Tilt by default");

        rig.integrator.request_mode(ModularMode::Stick);
        assert!(rig.controller.r_analog.tilt().is_some(), "the request waits for the next snapshot");

        rig.tick();
        let stick = rig.controller.r_analog.stick().expect("Stick mode");
        assert_eq!(
            stick.state.east,
            Digital { down: true, presses: 0, releases: 0 },
            "held, with its press spent in the tick before the swap",
        );
    }

    // Sticks and triggers.

    #[test]
    fn stick_inside_the_inner_deadzone_reads_zero() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::LeftStickX, 0.15);
        rig.tick();
        assert_eq!(rig.controller.l_analog.value, Vec2::ZERO);
    }

    #[test]
    fn stick_rescales_between_its_deadzones() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::LeftStickX, 0.55);
        rig.tick();
        assert_near(rig.controller.l_analog.value, Vec2::new(0.5, 0.0));

        rig.pad(GamepadInput::LeftStickX, 0.95);
        rig.tick();
        assert_near(rig.controller.l_analog.value, Vec2::new(1.0, 0.0));
    }

    #[test]
    fn stick_up_and_left_from_a_pad() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::LeftStickX, -1.0);
        rig.pad(GamepadInput::LeftStickY, 1.0);
        rig.tick();
        assert_near(rig.controller.l_analog.value, Vec2::new(-1.0, 1.0).normalize());
    }

    #[test]
    fn keys_on_a_diagonal_reach_length_one() {
        let mut rig = Rig::new();
        rig.key(KeyboardInput::KeyW, true);
        rig.key(KeyboardInput::KeyD, true);
        rig.tick();
        assert_near(rig.controller.l_analog.value, Vec2::new(1.0, 1.0).normalize());
    }

    #[test]
    fn each_direction_takes_its_largest_source() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::LeftStickX, -0.55);
        rig.key(KeyboardInput::KeyA, true);
        rig.tick();
        assert_near(rig.controller.l_analog.value, Vec2::new(-1.0, 0.0));
    }

    #[test]
    fn trigger_takes_the_larger_of_the_pad_and_the_mouse() {
        let mut rig = Rig::new();
        rig.pad(GamepadInput::LeftTrigger, 0.5);
        rig.tick();
        assert!((rig.controller.l_trigger.value - 0.5).abs() < 1e-5, "{}", rig.controller.l_trigger.value);

        rig.send(BackendEvent::mouse_input_key(MouseInput::Right, true));
        rig.tick();
        assert_eq!(rig.controller.l_trigger.value, 1.0);
    }

    // Tilt.

    #[test]
    fn tilt_signs_follow_world_rotation() {
        let tilt_after = |event: BackendEvent| {
            let mut rig = Rig::new();
            rig.integrator.request_mode(ModularMode::Tilt);
            rig.send(event);
            rig.tick();
            rig.controller.r_analog.tilt().expect("Tilt mode")
        };

        assert!(tilt_after(BackendEvent::mouse_input(MouseInput::MoveX, 100.0)).x < 0.0, "mouse right turns right");
        assert!(tilt_after(BackendEvent::mouse_input(MouseInput::MoveY, -100.0)).y > 0.0, "mouse up looks up");
        let stick = |input| BackendEvent::gamepad_input(input, 1.0, GamepadId::new(0));
        assert!(tilt_after(stick(GamepadInput::RightStickX)).x < 0.0, "stick right turns right");
        assert!(tilt_after(stick(GamepadInput::RightStickY)).y > 0.0, "stick up looks up");
    }

    #[test]
    fn tilt_sums_the_mouse_and_the_stick() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Tilt);
        rig.move_mouse(100.0, 0.0);
        rig.pad(GamepadInput::RightStickX, 1.0);
        rig.tick();

        let tilt = TiltSettings::DEFAULT;
        let from_mouse = 100.0 * tilt.mouse_sensitivity.x;
        let from_stick = tilt.stick_speed.x * TICK.as_secs_f64();
        let expected = Vec2::new(-(from_mouse + from_stick) as f32, 0.0);
        assert_near(rig.controller.r_analog.tilt().expect("Tilt mode"), expected);
    }

    #[test]
    fn motion_is_spent_in_a_mode_that_ignores_it() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Stick);
        rig.move_mouse(100.0, 100.0);
        rig.tick();

        rig.integrator.request_mode(ModularMode::Tilt);
        rig.tick();
        assert_eq!(rig.controller.r_analog.tilt(), Some(Vec2::ZERO), "no motion saved up from before the swap");
    }

    // Cursor.

    /// The cursor at the framebuffer's centre.
    const CENTRE: Cursor = Cursor { pixels: Vec2::new(160.0, 120.0), ndc: Vec2::ZERO };

    #[test]
    fn cursor_clamps_inside_the_framebuffer() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Cursor);

        rig.move_mouse(100_000.0, -100_000.0);
        rig.tick();
        assert_eq!(rig.cursor().ndc, Vec2::new(1.0, 1.0), "the top-right corner");
        assert_eq!(rig.cursor().pixels.floor(), Vec2::new(319.0, 0.0), "the last column, floored");

        rig.move_mouse(0.0, 200_000.0);
        rig.tick();
        assert_eq!(rig.cursor().ndc, Vec2::new(1.0, -1.0), "the bottom-right corner");
        assert_eq!(rig.cursor().pixels.floor(), Vec2::new(319.0, 239.0), "the last pixel, floored");
    }

    #[test]
    fn cursor_moves_in_framebuffer_pixels() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Cursor);
        rig.move_mouse(40.0, 40.0);
        rig.tick();

        let moved = 40.0 * CursorSettings::DEFAULT.mouse_sensitivity as f32;
        assert_near(rig.cursor().pixels, Vec2::new(160.0 + moved, 120.0 + moved));
        assert_near(rig.cursor().ndc, Vec2::new(moved * 2.0 / 320.0, -moved * 2.0 / 240.0));
    }

    #[test]
    fn cursor_keeps_its_relative_spot_when_the_framebuffer_changes() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Cursor);
        rig.move_mouse(320.0, 0.0);
        rig.tick();
        let before = rig.cursor();

        rig.tick_at(FRAMEBUFFER * 2.0);
        let after = rig.cursor();
        assert_eq!(after.ndc, before.ndc);
        assert_near(after.pixels, before.pixels * 2.0);
    }

    #[test]
    fn each_cursor_request_centres_it() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Cursor);
        rig.tick();
        assert_eq!(rig.cursor(), CENTRE, "the first request");

        rig.move_mouse(400.0, 0.0);
        rig.tick();
        assert_ne!(rig.cursor(), CENTRE);

        rig.integrator.request_mode(ModularMode::Cursor);
        rig.tick();
        assert_eq!(rig.cursor(), CENTRE, "a request while already in Cursor");
    }

    #[test]
    fn cursor_follows_the_right_stick() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Cursor);
        rig.pad(GamepadInput::RightStickX, 1.0);
        rig.pad(GamepadInput::RightStickY, 1.0);
        rig.tick();
        let pixels = rig.cursor().pixels;
        assert!(pixels.x > CENTRE.pixels.x, "stick right moves right: {pixels}");
        assert!(pixels.y < CENTRE.pixels.y, "stick up moves up the screen: {pixels}");
    }

    // The default layout's controls, end to end.

    #[test]
    fn stick_mode_reads_the_right_stick_through_its_deadzone() {
        let mut rig = Rig::new();
        rig.integrator.request_mode(ModularMode::Stick);
        rig.pad(GamepadInput::RightStickX, 0.55);
        rig.tick();
        assert_near(rig.controller.r_analog.stick().expect("Stick mode").value, Vec2::new(0.5, 0.0));
    }

    #[test]
    fn each_control_uses_its_own_deadzone() {
        let mut rig = Rig::with_settings(Settings {
            l_stick: DeadzoneSettings::NONE,
            r_stick: DeadzoneSettings { inner: 0.5, outer: 0.0 },
            l_trigger: DeadzoneSettings { inner: 0.25, outer: 0.25 },
            r_trigger: DeadzoneSettings { inner: 0.25, outer: 0.0 },
            ..Settings::DEFAULT
        });
        rig.integrator.request_mode(ModularMode::Stick);
        for input in
            [GamepadInput::LeftStickX, GamepadInput::RightStickX, GamepadInput::LeftTrigger, GamepadInput::RightTrigger]
        {
            rig.pad(input, 0.75);
        }
        rig.tick();

        let readings = [
            ("left stick", rig.controller.l_analog.value.x, 0.75),
            ("right stick", rig.controller.r_analog.stick().expect("Stick mode").value.x, 0.5),
            ("left trigger", rig.controller.l_trigger.value, 1.0),
            ("right trigger", rig.controller.r_trigger.value, 0.5 / 0.75),
        ];
        for (control, read, expected) in readings {
            assert!((read - expected).abs() < 1e-6, "{control} read {read}, not {expected}");
        }
    }

    #[test]
    fn trigger_presses_past_its_band_and_releases_below_it() {
        let mut rig = Rig::new();
        let pull = |rig: &mut Rig, value| {
            rig.pad(GamepadInput::LeftTrigger, value);
            rig.tick();
            rig.controller.l_trigger.state
        };
        assert!(!pull(&mut rig, 0.55).down, "short of 0.6");
        assert_eq!(pull(&mut rig, 0.65), Digital { down: true, presses: 1, releases: 0 });
        assert!(pull(&mut rig, 0.5).down, "inside the band");
        assert_eq!(pull(&mut rig, 0.35), Digital { down: false, presses: 0, releases: 1 });
    }

    #[test]
    fn opposite_keys_cancel_on_the_stick() {
        let mut rig = Rig::new();
        rig.key(KeyboardInput::KeyA, true);
        rig.key(KeyboardInput::KeyD, true);
        rig.tick();
        let stick = rig.controller.l_analog;
        assert_eq!(stick.value, Vec2::ZERO, "the axis cancels");
        assert!(!stick.state.west.down && !stick.state.east.down, "and so do its directions");
    }
}
