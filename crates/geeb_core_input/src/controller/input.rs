//! The controller's inputs as the mapping stage targets them, one per
//! digital control or stick direction.

/// One input of the [`Controller`](super::Controller) that a raw input can be
/// bound to.
///
/// Each is numbered, so it indexes the mapping stage's table of targets.
/// Each stick is split into its four directions, so a key can drive one
/// direction and an axis can feed its two halves separately. The right
/// stick has no inputs per right-analog mode: the snapshot applies the mode
/// to it, together with mouse motion, which isn't bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum ControllerInput {
    /// The top face button.
    FaceNorth,
    /// The right face button.
    FaceEast,
    /// The bottom face button.
    FaceSouth,
    /// The left face button.
    FaceWest,

    /// The d-pad's up direction.
    DirNorth,
    /// The d-pad's right direction.
    DirEast,
    /// The d-pad's down direction.
    DirSouth,
    /// The d-pad's left direction.
    DirWest,

    /// The menu button.
    Menu,
    /// The pause button.
    Pause,

    /// The left stick's click.
    LClick,
    /// The right stick's click.
    RClick,

    /// The left shoulder button.
    LShoulder,
    /// The right shoulder button.
    RShoulder,

    /// The left trigger.
    LTrigger,
    /// The right trigger.
    RTrigger,

    /// The left stick pushed up.
    LAnalogStickNorth,
    /// The left stick pushed right.
    LAnalogStickEast,
    /// The left stick pushed down.
    LAnalogStickSouth,
    /// The left stick pushed left.
    LAnalogStickWest,

    /// The right stick pushed up.
    RAnalogStickNorth,
    /// The right stick pushed right.
    RAnalogStickEast,
    /// The right stick pushed down.
    RAnalogStickSouth,
    /// The right stick pushed left.
    RAnalogStickWest,
}

impl ControllerInput {
    /// The number of controller inputs, and so the length of a table
    /// indexed by them.
    pub const SIZE: usize = ControllerInput::RAnalogStickWest as usize + 1;

    /// Every controller input, in index order, so `ALL[i] as usize == i`.
    pub const ALL: [Self; Self::SIZE] = [
        Self::FaceNorth,
        Self::FaceEast,
        Self::FaceSouth,
        Self::FaceWest,
        Self::DirNorth,
        Self::DirEast,
        Self::DirSouth,
        Self::DirWest,
        Self::Menu,
        Self::Pause,
        Self::LClick,
        Self::RClick,
        Self::LShoulder,
        Self::RShoulder,
        Self::LTrigger,
        Self::RTrigger,
        Self::LAnalogStickNorth,
        Self::LAnalogStickEast,
        Self::LAnalogStickSouth,
        Self::LAnalogStickWest,
        Self::RAnalogStickNorth,
        Self::RAnalogStickEast,
        Self::RAnalogStickSouth,
        Self::RAnalogStickWest,
    ];

    /// The input at `index` in a table indexed by them, or `None` past the
    /// end.
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        if index < Self::SIZE { Some(Self::ALL[index]) } else { None }
    }

    /// The direction opposite this one on the same d-pad or stick, or `None`
    /// for an input with no opposite. Opposites cancel: while both are held,
    /// neither reads as down.
    #[must_use]
    pub const fn opposite(self) -> Option<Self> {
        Some(match self {
            Self::DirNorth => Self::DirSouth,
            Self::DirSouth => Self::DirNorth,
            Self::DirEast => Self::DirWest,
            Self::DirWest => Self::DirEast,
            Self::LAnalogStickNorth => Self::LAnalogStickSouth,
            Self::LAnalogStickSouth => Self::LAnalogStickNorth,
            Self::LAnalogStickEast => Self::LAnalogStickWest,
            Self::LAnalogStickWest => Self::LAnalogStickEast,
            Self::RAnalogStickNorth => Self::RAnalogStickSouth,
            Self::RAnalogStickSouth => Self::RAnalogStickNorth,
            Self::RAnalogStickEast => Self::RAnalogStickWest,
            Self::RAnalogStickWest => Self::RAnalogStickEast,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_index_inverts_the_cast_for_every_input() {
        for (index, &input) in ControllerInput::ALL.iter().enumerate() {
            assert_eq!(input as usize, index, "{input:?} is out of order in ALL");
            assert_eq!(ControllerInput::from_index(index), Some(input));
        }
        assert_eq!(ControllerInput::from_index(ControllerInput::SIZE), None);
    }

    #[test]
    fn opposites_pair_up_and_only_directions_have_one() {
        let mut paired = 0;
        for input in ControllerInput::ALL {
            if let Some(opposite) = input.opposite() {
                assert_ne!(opposite, input);
                assert_eq!(opposite.opposite(), Some(input), "{input:?} and {opposite:?} pair both ways");
                paired += 1;
            }
        }
        assert_eq!(paired, 12, "the d-pad's and both sticks' four directions");
        assert_eq!(ControllerInput::FaceNorth.opposite(), None, "face buttons can be held together");
    }
}
