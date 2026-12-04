//! Bindings: which raw input feeds which controller inputs, and at what
//! thresholds.

use std::collections::HashMap;

use crate::{
    backend::{GamepadInput, KeyboardInput, MouseInput},
    controller::ControllerInput,
};

/// Every binding a player's mapping uses, by source.
pub type Bindings = HashMap<BindingKey, Binding>;

/// A raw input a binding is keyed by: the same for every pad, so one binding
/// serves every pad a player holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindingKey {
    Gamepad(GamepadInput),
    Keyboard(KeyboardInput),
    Mouse(MouseInput),
}

/// One side of a binding: the target it presses, and its thresholds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BindingTarget {
    pub input: ControllerInput,
    pub release: f64,
    pub press: f64,
}

impl BindingTarget {
    /// The default hysteresis band's width, between pressing and releasing.
    pub const DEFAULT_BAND: f64 = 0.1;

    /// A target pressed past `press` and released
    /// [`DEFAULT_BAND`](Self::DEFAULT_BAND) nearer to rest.
    ///
    /// `press` is signed: positive for a target above rest, negative for one
    /// below it. If `press` is nearer to rest than the band, the release is
    /// clamped to rest, so a value at rest always releases.
    #[must_use]
    pub const fn with_default_band(input: ControllerInput, press: f64) -> Self {
        let release =
            if press > 0.0 { (press - Self::DEFAULT_BAND).max(0.0) } else { (press + Self::DEFAULT_BAND).min(0.0) };
        Self { input, release, press }
    }

    #[must_use]
    pub const fn threshold_for(self, was_pressed_before: bool) -> f64 {
        if was_pressed_before { self.release } else { self.press }
    }
}

/// How one raw input feeds the controller: a target above rest, optionally
/// one below it, a scale applied first, and whether each event is a tap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Binding {
    pub above: BindingTarget,
    pub below: Option<BindingTarget>,
    pub scale: f64,
    pub momentary: bool,
}

impl Binding {
    /// A button or key, pressing `target` past 0.5.
    #[must_use]
    pub const fn button(target: ControllerInput) -> Self {
        Self { above: BindingTarget::with_default_band(target, 0.5), below: None, scale: 1.0, momentary: false }
    }

    /// An analog trigger, pressing `target` past 0.6 and releasing it below
    /// 0.4.
    #[must_use]
    pub const fn trigger(target: ControllerInput) -> Self {
        Self {
            above: BindingTarget { input: target, release: 0.4, press: 0.6 },
            below: None,
            scale: 1.0,
            momentary: false,
        }
    }

    /// One axis of a stick, or anything else centred on zero: `above` past
    /// 0.5, and `below` past −0.5.
    #[must_use]
    pub const fn axis(above: ControllerInput, below: ControllerInput) -> Self {
        Self {
            above: BindingTarget::with_default_band(above, 0.5),
            below: Some(BindingTarget::with_default_band(below, -0.5)),
            scale: 1.0,
            momentary: false,
        }
    }

    /// This binding with its value multiplied by `scale` before the
    /// thresholds.
    #[must_use]
    pub const fn scaled(self, scale: f64) -> Self {
        Self { scale, ..self }
    }

    /// This binding with each event applied and then released at once, for
    /// deltas such as scrolling.
    #[must_use]
    pub const fn momentary(self) -> Self {
        Self { momentary: true, ..self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_band_release_is_clamped_to_rest() {
        assert_eq!(BindingTarget::with_default_band(ControllerInput::LAnalogStickEast, 0.0625).release, 0.0);
        assert_eq!(BindingTarget::with_default_band(ControllerInput::LAnalogStickWest, -0.0625).release, 0.0);
    }
}
