//! How the mapping stage fills a snapshot: crate-internal constructors and
//! setters for the controller's types, kept apart from the types carts read.

use glam::{DVec2, Vec2};

use super::{Axis2, Controller, ControllerInput, Cursor, Digital, Modular, ModularMode};

impl Controller {
    /// Sets the digital state `input` reports in. The right stick's
    /// directions are set only when the right analog is in `Stick` mode.
    pub(crate) const fn update_digital(&mut self, input: ControllerInput, state: Digital) {
        match input {
            ControllerInput::FaceNorth => self.face.north = state,
            ControllerInput::FaceEast => self.face.east = state,
            ControllerInput::FaceSouth => self.face.south = state,
            ControllerInput::FaceWest => self.face.west = state,
            ControllerInput::DirNorth => self.dir.north = state,
            ControllerInput::DirEast => self.dir.east = state,
            ControllerInput::DirSouth => self.dir.south = state,
            ControllerInput::DirWest => self.dir.west = state,
            ControllerInput::Menu => self.menu = state,
            ControllerInput::Pause => self.pause = state,
            ControllerInput::LClick => self.l_click = state,
            ControllerInput::RClick => self.r_click = state,
            ControllerInput::LShoulder => self.l_shoulder = state,
            ControllerInput::RShoulder => self.r_shoulder = state,
            ControllerInput::LTrigger => self.l_trigger.state = state,
            ControllerInput::RTrigger => self.r_trigger.state = state,
            ControllerInput::LAnalogStickNorth => self.l_analog.state.north = state,
            ControllerInput::LAnalogStickEast => self.l_analog.state.east = state,
            ControllerInput::LAnalogStickSouth => self.l_analog.state.south = state,
            ControllerInput::LAnalogStickWest => self.l_analog.state.west = state,
            ControllerInput::RAnalogStickNorth => {
                if let Modular::Stick(stick) = &mut self.r_analog {
                    stick.state.north = state;
                }
            }
            ControllerInput::RAnalogStickEast => {
                if let Modular::Stick(stick) = &mut self.r_analog {
                    stick.state.east = state;
                }
            }
            ControllerInput::RAnalogStickSouth => {
                if let Modular::Stick(stick) = &mut self.r_analog {
                    stick.state.south = state;
                }
            }
            ControllerInput::RAnalogStickWest => {
                if let Modular::Stick(stick) = &mut self.r_analog {
                    stick.state.west = state;
                }
            }
        }
    }
}

impl Modular {
    /// A reading in `mode` with nothing in it yet: zero for `Tilt` and
    /// `Stick`, and the origin for `Cursor`.
    #[must_use]
    pub(crate) fn empty(mode: ModularMode) -> Self {
        match mode {
            ModularMode::Tilt => Self::Tilt(Vec2::ZERO),
            ModularMode::Cursor => Self::Cursor(Cursor::default()),
            ModularMode::Stick => Self::Stick(Axis2::default()),
        }
    }
}

impl Cursor {
    /// The cursor at `ndc` on a framebuffer `framebuffer` pixels in size.
    ///
    /// NDC is mapped to pixels with y flipped, then clamped to just inside
    /// the framebuffer's right and bottom edges. The clamp is applied in
    /// `f32`, since an `f64` just under the edge rounds back up to it.
    #[must_use]
    pub(crate) fn from_ndc(ndc: DVec2, framebuffer: DVec2) -> Self {
        let pixels = (DVec2::new(ndc.x, -ndc.y).midpoint(DVec2::ONE) * framebuffer).as_vec2();
        let max = framebuffer.as_vec2();
        Self { pixels: pixels.clamp(Vec2::ZERO, Vec2::new(max.x.next_down(), max.y.next_down())), ndc: ndc.as_vec2() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small framebuffer, as a low-resolution cart would use.
    const FRAMEBUFFER: DVec2 = DVec2::new(320.0, 240.0);

    #[test]
    fn every_input_sets_its_own_field() {
        let held = Digital { down: true, presses: 1, releases: 0 };
        let blank = Controller { r_analog: Modular::empty(ModularMode::Stick), ..Controller::default() };
        let mut seen = Vec::new();
        for input in ControllerInput::ALL {
            let mut controller = blank;
            controller.update_digital(input, held);
            assert_ne!(controller, blank, "{input:?} set nothing");
            assert!(!seen.contains(&controller), "{input:?} set a field another input sets");
            seen.push(controller);
        }
    }

    #[test]
    fn right_stick_directions_need_stick_mode() {
        let held = Digital { down: true, presses: 1, releases: 0 };
        let mut controller = Controller { r_analog: Modular::empty(ModularMode::Tilt), ..Controller::default() };
        controller.update_digital(ControllerInput::RAnalogStickEast, held);
        assert_eq!(controller.r_analog, Modular::empty(ModularMode::Tilt));
    }

    #[test]
    fn empty_readings_match_their_mode() {
        assert_eq!(Modular::empty(ModularMode::Tilt).tilt(), Some(Vec2::ZERO));
        assert_eq!(Modular::empty(ModularMode::Cursor).cursor(), Some(Cursor::default()));
        assert_eq!(Modular::empty(ModularMode::Stick).stick(), Some(Axis2::default()));
    }

    #[test]
    fn default_mode_and_default_reading_agree() {
        assert_eq!(Modular::empty(ModularMode::default()), Modular::default());
    }

    #[test]
    fn cursor_from_ndc_centre_and_corners() {
        assert_eq!(Cursor::from_ndc(DVec2::ZERO, FRAMEBUFFER).pixels, Vec2::new(160.0, 120.0));
        assert_eq!(Cursor::from_ndc(DVec2::new(-1.0, 1.0), FRAMEBUFFER).pixels, Vec2::ZERO, "top-left");
        assert_eq!(
            Cursor::from_ndc(DVec2::new(1.0, 1.0), FRAMEBUFFER).pixels.floor(),
            Vec2::new(319.0, 0.0),
            "top-right"
        );
        assert_eq!(
            Cursor::from_ndc(DVec2::new(1.0, -1.0), FRAMEBUFFER).pixels.floor(),
            Vec2::new(319.0, 239.0),
            "bottom-right"
        );
    }
}
