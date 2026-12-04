//! The tick-time settings, and the arithmetic each applies: deadzones, and
//! the right analog's speeds, sensitivities and curves.

use glam::DVec2;

/// One player's tick-time settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub l_stick: DeadzoneSettings,
    pub r_stick: DeadzoneSettings,
    pub l_trigger: DeadzoneSettings,
    pub r_trigger: DeadzoneSettings,
    pub tilt: TiltSettings,
    pub cursor: CursorSettings,
}

impl Settings {
    /// GEEB's defaults for every setting.
    pub const DEFAULT: Self = Self {
        l_stick: DeadzoneSettings::STICK,
        r_stick: DeadzoneSettings::STICK,
        l_trigger: DeadzoneSettings::TRIGGER,
        r_trigger: DeadzoneSettings::TRIGGER,
        tilt: TiltSettings::DEFAULT,
        cursor: CursorSettings::DEFAULT,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeadzoneSettings {
    pub inner: f64,
    pub outer: f64,
}

impl DeadzoneSettings {
    /// A stick's default: generous inside, for worn sticks that drift, and a
    /// little at the edge, so a stick that falls short of 1 still reaches it.
    pub const STICK: Self = Self { inner: 0.15, outer: 0.05 };

    /// A trigger's default: about five of a pad's 1/255 steps at each end,
    /// so a trigger resting a step off zero reads 0, and a worn one that
    /// tops out just short of 1 still reaches it.
    pub const TRIGGER: Self = Self { inner: 0.02, outer: 0.02 };

    /// No deadzone at either end.
    pub const NONE: Self = Self { inner: 0.0, outer: 0.0 };

    /// `magnitude` rescaled to ramp from 0 at the inner deadzone to 1 at the
    /// outer one, and clamped to that range.
    #[must_use]
    pub fn rescale(self, magnitude: f64) -> f64 {
        ((magnitude - self.inner) / (1.0 - self.inner - self.outer)).clamp(0.0, 1.0)
    }

    /// A stick's vector through a radial deadzone: zero inside the inner
    /// deadzone, and its length rescaled beyond it, so it never exceeds 1.
    #[must_use]
    pub fn radial(self, v: DVec2) -> DVec2 {
        let length = v.length();
        if length <= self.inner {
            return DVec2::ZERO;
        }
        v / length * self.rescale(length)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TiltSettings {
    pub stick_speed: DVec2,
    pub mouse_sensitivity: DVec2,
    pub curve: f64,
}

impl TiltSettings {
    /// The defaults, tuned by feel.
    ///
    /// The stick turns at about 170° a second on both axes at full
    /// deflection, through a squared curve for precise small movements. The
    /// mouse turns about 0.22° per count, a full turn in about 5 cm at
    /// 800 DPI.
    pub const DEFAULT: Self =
        Self { stick_speed: DVec2::new(3.0, 3.0), mouse_sensitivity: DVec2::splat(1.0 / 256.0), curve: 2.0 };

    /// The rotation for one tick, in world rotation angles: the stick's rate
    /// over `dt` seconds plus the mouse's motion. Positive x turns left and
    /// positive y looks up, so the stick's x and the mouse's x and y (screen
    /// coordinates, y down) are negated.
    #[must_use]
    pub fn look(self, stick: DVec2, motion: DVec2, dt: f64) -> DVec2 {
        let from_stick = curve(stick, self.curve) * self.stick_speed * dt;
        let from_mouse = motion * self.mouse_sensitivity;
        DVec2::new(-from_stick.x - from_mouse.x, from_stick.y - from_mouse.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorSettings {
    pub stick_speed: f64,
    pub mouse_sensitivity: f64,
    pub curve: f64,
}

impl CursorSettings {
    /// Starting values, to be tuned by feel, in framebuffer pixels, so they
    /// depend on its resolution.
    ///
    /// At full deflection the stick crosses a 320-pixel framebuffer in about
    /// a second, through a squared curve. The mouse crosses it in about 1280
    /// counts, roughly a desktop pointer's travel.
    pub const DEFAULT: Self = Self { stick_speed: 300.0, mouse_sensitivity: 0.25, curve: 2.0 };

    /// The movement for one tick, in framebuffer pixels with y down: the
    /// stick's rate over `dt` seconds, its y flipped, plus the mouse's
    /// motion.
    #[must_use]
    pub fn moved(self, stick: DVec2, motion: DVec2, dt: f64) -> DVec2 {
        let from_stick = curve(stick, self.curve) * self.stick_speed * dt;
        motion * self.mouse_sensitivity + DVec2::new(from_stick.x, -from_stick.y)
    }
}

/// `v` with its length raised to `exponent`, keeping its direction.
fn curve(v: DVec2, exponent: f64) -> DVec2 {
    v.normalize_or_zero() * v.length().powf(exponent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second, so speeds read directly.
    const SECOND: f64 = 1.0;

    #[test]
    fn rescale_ramps_between_the_deadzones() {
        let dz = DeadzoneSettings { inner: 0.25, outer: 0.25 };
        assert_eq!(dz.rescale(0.0), 0.0, "below the inner deadzone");
        assert_eq!(dz.rescale(0.25), 0.0, "at the inner edge");
        assert_eq!(dz.rescale(0.5), 0.5, "halfway");
        assert_eq!(dz.rescale(0.75), 1.0, "at the outer edge");
        assert_eq!(dz.rescale(1.0), 1.0, "past it");
    }

    #[test]
    fn radial_zeroes_inside_and_keeps_direction_outside() {
        let dz = DeadzoneSettings { inner: 0.25, outer: 0.25 };
        assert_eq!(dz.radial(DVec2::new(0.25, 0.0)), DVec2::ZERO);
        assert_eq!(dz.radial(DVec2::new(0.0, -0.5)), DVec2::new(0.0, -0.5));
    }

    #[test]
    fn radial_with_no_deadzone_keeps_rest_at_rest() {
        assert_eq!(DeadzoneSettings::NONE.radial(DVec2::ZERO), DVec2::ZERO, "no division by a zero length");
    }

    #[test]
    fn curve_keeps_direction_and_full_deflection() {
        assert_eq!(curve(DVec2::new(0.5, 0.0), 2.0), DVec2::new(0.25, 0.0));
        assert_eq!(curve(DVec2::new(0.0, -1.0), 2.0), DVec2::new(0.0, -1.0));
        assert_eq!(curve(DVec2::ZERO, 2.0), DVec2::ZERO);
    }

    #[test]
    fn look_turns_right_and_looks_up_with_both_sources() {
        let tilt = TiltSettings { stick_speed: DVec2::ONE, mouse_sensitivity: DVec2::ONE, curve: 1.0 };
        assert!(tilt.look(DVec2::X, DVec2::ZERO, SECOND).x < 0.0, "stick right turns right");
        assert!(tilt.look(DVec2::Y, DVec2::ZERO, SECOND).y > 0.0, "stick up looks up");
        assert!(tilt.look(DVec2::ZERO, DVec2::X, SECOND).x < 0.0, "mouse right turns right");
        assert!(tilt.look(DVec2::ZERO, -DVec2::Y, SECOND).y > 0.0, "mouse up looks up");
    }

    #[test]
    fn look_sums_the_stick_over_dt_and_the_mouse() {
        let tilt = TiltSettings { stick_speed: DVec2::new(2.0, 1.0), mouse_sensitivity: DVec2::splat(0.5), curve: 1.0 };
        assert_eq!(tilt.look(DVec2::X, DVec2::new(4.0, 0.0), 0.25), DVec2::new(-2.5, 0.0));
    }

    #[test]
    fn moved_is_in_pixels_with_y_down() {
        let cursor = CursorSettings { stick_speed: 100.0, mouse_sensitivity: 0.5, curve: 1.0 };
        assert_eq!(
            cursor.moved(DVec2::Y, DVec2::ZERO, SECOND),
            DVec2::new(0.0, -100.0),
            "stick up moves up the screen"
        );
        assert_eq!(
            cursor.moved(DVec2::ZERO, DVec2::new(10.0, 10.0), SECOND),
            DVec2::new(5.0, 5.0),
            "mouse motion as is"
        );
    }
}
