//! Frame capture, for checking the render without a person at the screen:
//! the cart renders chosen viewpoints, GEEB saves each as a PNG, then the
//! cart exits. Native only, set up through environment variables:
//!
//! - `SHADOWS_CAPTURE`: any value turns capture on, with a fixed framebuffer
//!   of 960×540, so captures from any machine can be compared. GEEB writes the
//!   files into `GEEB_CAPTURE_DIR`, or `captures` in the working directory.
//! - `SHADOWS_VIEWPOINTS`: which viewpoints to capture, numbered from 1 and
//!   separated by commas. All of them by default.
//! - `SHADOWS_CAMERA`: a camera pose to capture as well, as the right
//!   stick's click logs it. Only that pose unless `SHADOWS_VIEWPOINTS` is
//!   set too.
//! - `SHADOWS_VIEW`: `volumes` or `counts`, for a debug view.
//! - `SHADOWS_ADVANCE`: seconds to move the moving light and the movers on
//!   before capturing. Nothing moves while capturing.
//! - `SHADOWS_STRIKE`: seconds into a lightning strike to hold it at, such
//!   as 0.01 for its first peak. No lightning by default.
//!
//! Each capture is the framebuffer, not what the present makes of it, so it
//! shows nothing of scaling or frame pacing. GEEB encodes it to sRGB as the
//! present does, clamped at paper white.

use std::{collections::VecDeque, env, num::NonZeroU32};

use crate::camera::FlyCamera;
use geeb::{CaptureTarget, CartCtx, config::FramebufferSizing};

/// The framebuffer while capturing: fixed, so captures can be compared.
pub(crate) const FRAMEBUFFER: FramebufferSizing = FramebufferSizing::Fixed {
    width: NonZeroU32::new(960).expect("non-zero"),
    height: NonZeroU32::new(540).expect("non-zero"),
};

/// What to capture, read from the environment.
pub(crate) struct Settings {
    /// Viewpoint indices from 0, or `None` for all of them.
    viewpoints: Option<Vec<usize>>,
    /// A pose to capture after the viewpoints.
    camera: Option<FlyCamera>,
    /// The debug view's name, as `SHADOWS_VIEW` gives it.
    pub(crate) view: Option<String>,
    pub(crate) advance: f64,
    pub(crate) strike: Option<f64>,
}

impl Settings {
    /// The settings, or `None` if `SHADOWS_CAPTURE` isn't set. A value that
    /// doesn't parse is reported and ignored.
    ///
    /// The cart's `prepare` reads these, before GEEB installs its logger, so
    /// problems go to standard error themselves.
    pub(crate) fn from_env() -> Option<Self> {
        env::var_os("SHADOWS_CAPTURE")?;
        let viewpoints = env::var("SHADOWS_VIEWPOINTS").ok().map(|list| parse_viewpoints(&list));
        let camera = env::var("SHADOWS_CAMERA").ok().and_then(|pose| {
            let camera = FlyCamera::from_pose(&pose);
            if camera.is_none() {
                eprintln!("shadows: SHADOWS_CAMERA isn't a pose: {pose:?}");
            }
            camera
        });
        Some(Self {
            viewpoints,
            camera,
            view: env::var("SHADOWS_VIEW").ok(),
            advance: seconds("SHADOWS_ADVANCE").unwrap_or(0.0),
            strike: seconds("SHADOWS_STRIKE"),
        })
    }
}

/// Viewpoint indices from 0, from a list of numbers from 1 separated by
/// commas. Anything that isn't a positive number is reported and skipped.
pub(crate) fn parse_viewpoints(list: &str) -> Vec<usize> {
    list.split(',')
        .filter_map(|number| match number.trim().parse::<usize>() {
            Ok(n) if n > 0 => Some(n - 1),
            _ => {
                eprintln!("shadows: no viewpoint {number:?}");
                None
            }
        })
        .collect()
}

/// Seconds from environment variable `name`, if it's set and parses.
fn seconds(name: &str) -> Option<f64> {
    let value = env::var(name).ok()?;
    let parsed = parse_seconds(&value);
    if parsed.is_none() {
        eprintln!("shadows: {name} isn't a number of seconds: {value:?}");
    }
    parsed
}

/// `value` as seconds, if it's a finite number no less than zero.
fn parse_seconds(value: &str) -> Option<f64> {
    value.parse().ok().filter(|s: &f64| s.is_finite() && *s >= 0.0)
}

/// The capture in progress: which viewpoints are left, and whether one is
/// being drawn or saved.
pub(crate) struct Capture {
    /// Viewpoints left to capture, next first. The index one past the
    /// scene's viewpoints is `camera`.
    left: VecDeque<usize>,
    camera: Option<FlyCamera>,
    /// The name of the viewpoint jumped to and not yet drawn.
    jumped: Option<String>,
    /// Whether a capture has been requested and GEEB hasn't finished it.
    saving: bool,
}

/// What [`Capture::tick`] wants of the cart.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Jump to this viewpoint, to be drawn and captured.
    Jump(usize),
    /// Wait: a viewpoint is being drawn or saved.
    Wait,
    /// Every viewpoint is saved.
    Done,
}

impl Capture {
    /// Starts capturing with `settings`, among `viewpoints` viewpoints.
    pub(crate) fn new(settings: &Settings, viewpoints: usize) -> Self {
        let mut left: VecDeque<usize> = match &settings.viewpoints {
            Some(chosen) => chosen.iter().copied().filter(|&v| v < viewpoints).collect(),
            None if settings.camera.is_some() => VecDeque::new(),
            None => (0..viewpoints).collect(),
        };
        if settings.camera.is_some() {
            left.push_back(viewpoints);
        }
        Self { left, camera: settings.camera, jumped: None, saving: false }
    }

    /// The pose from `SHADOWS_CAMERA`, if one was given.
    pub(crate) const fn camera(&self) -> Option<FlyCamera> {
        self.camera
    }

    /// Says what to do next. `name` names viewpoint `index`, for its file.
    pub(crate) fn tick(&mut self, name: impl Fn(usize) -> String) -> Step {
        if self.jumped.is_some() || self.saving {
            return Step::Wait;
        }
        match self.left.pop_front() {
            Some(index) => {
                self.jumped = Some(format!("{}-{}", index + 1, name(index)));
                Step::Jump(index)
            }
            None => Step::Done,
        }
    }

    /// Asks GEEB to capture the frame just drawn, if it's one to capture.
    pub(crate) fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        if let Some(name) = self.take_drawn() {
            ctx.request_capture(CaptureTarget::Framebuffer, name);
        }
    }

    /// Returns the name to capture the frame just drawn under, if it's one
    /// to capture, and notes that it's being saved.
    fn take_drawn(&mut self) -> Option<String> {
        let name = self.jumped.take()?;
        self.saving = true;
        Some(name)
    }

    /// Notes that GEEB finished the requested capture, so the next viewpoint
    /// can go.
    pub(crate) const fn finished(&mut self) {
        self.saving = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture of every viewpoint among `viewpoints`, with no pose.
    fn capture(viewpoints: usize) -> Capture {
        let settings = Settings { viewpoints: None, camera: None, view: None, advance: 0.0, strike: None };
        Capture::new(&settings, viewpoints)
    }

    /// Names viewpoint `index` for its file.
    fn name(index: usize) -> String {
        format!("view{index}")
    }

    #[test]
    fn each_viewpoint_is_jumped_to_drawn_saved_then_stepped_past() {
        let mut capture = capture(2);

        assert_eq!(capture.tick(name), Step::Jump(0));
        assert_eq!(capture.tick(name), Step::Wait, "waits while drawing");
        assert_eq!(capture.take_drawn().as_deref(), Some("1-view0"));
        assert_eq!(capture.tick(name), Step::Wait, "waits while saving");
        assert_eq!(capture.take_drawn(), None, "a later draw requests nothing");

        capture.finished();
        assert_eq!(capture.tick(name), Step::Jump(1));
        assert_eq!(capture.take_drawn().as_deref(), Some("2-view1"));
        capture.finished();
        assert_eq!(capture.tick(name), Step::Done);
    }

    #[test]
    fn a_draw_before_any_jump_requests_nothing() {
        let mut capture = capture(1);
        assert_eq!(capture.take_drawn(), None);
        assert_eq!(capture.tick(name), Step::Jump(0));
    }

    #[test]
    fn nothing_to_capture_is_done_at_once() {
        assert_eq!(capture(0).tick(name), Step::Done);
    }

    #[test]
    fn viewpoints_are_numbered_from_1() {
        assert_eq!(parse_viewpoints("1"), [0]);
        assert_eq!(parse_viewpoints("3, 1,2"), [2, 0, 1]);
    }

    #[test]
    fn anything_but_a_positive_viewpoint_is_skipped() {
        assert_eq!(parse_viewpoints("0,2,-1,two,,4"), [1, 3]);
    }

    #[test]
    fn seconds_are_finite_and_not_negative() {
        assert_eq!(parse_seconds("0"), Some(0.0));
        assert_eq!(parse_seconds("0.01"), Some(0.01));
        for value in ["-0.5", "inf", "NaN", "soon", ""] {
            assert_eq!(parse_seconds(value), None, "{value:?}");
        }
    }
}
