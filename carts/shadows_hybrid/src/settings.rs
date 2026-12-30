//! What a run is set to from the environment, read once, the first time
//! anything asks, and the same from then on.
//!
//! | Variable | Values | |
//! | --- | --- | --- |
//! | `SHADOWS_SCENE` | `room`, `mall`, `piles` | The scene; `room` without it. |
//! | `SHADOWS_SIZING` | `fixed`, or a render scale | GEEB's fixed 640×360, or the window's size times the scale; the window's size without it. |
//! | `SHADOWS_EDGES` | anything | Draws the edge overlay. |
//! | `SHADOWS_FLASHLIGHT` | anything | Starts with the flashlight on. |
//! | `SHADOWS_PILE_RES` | `full`, `half` | Finds pile shadows at full or half resolution; full without it. |
//! | `SHADOWS_PILE_VIEW` | `steps`, `classes`, `capped` | Shows the pile test's march in place of the lit scene, at full resolution only. |
//! | `SHADOWS_PILE_REBAKE` | anything | Bakes every pile's field every frame, to time it. |
//! | `SHADOWS_UPLOAD` | a number of KiB | How fast the materials are uploaded, a second; the queue's default rate without it. |
//!
//! Frame capture and benchmarking read their own variables, natively
//! ([`tools`](crate::tools)). A value that isn't one of the above is
//! logged and the default used.
//!
//! Web has no environment, so there `SHADOWS_SCENE` and `SHADOWS_UPLOAD` are
//! what they were when the cart was built, and the rest are at their defaults.

use std::sync::OnceLock;

use crate::scenes::Scene;
use geeb::config::FramebufferSizing;
use geeb_util_wgpu::UploadRate;

/// How the pile test shows what it did, in place of the lit scene.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PileView {
    /// The lit scene.
    Off,
    /// Each tested pixel's march steps, as a heat ramp.
    Steps,
    /// How each pixel was decided: missing every pile's bounds, marched,
    /// or out of steps.
    Classes,
    /// Only the pixels out of steps.
    Capped,
}

/// Every setting from the environment but the sizing.
#[derive(Debug)]
pub(crate) struct Settings {
    pub(crate) scene: Scene,
    /// Whether the edge overlay is drawn.
    pub(crate) edges: bool,
    /// Whether the flashlight starts on, for benchmarking and capture.
    pub(crate) flashlight: bool,
    /// Whether pile shadows are found at half resolution.
    pub(crate) pile_half: bool,
    pub(crate) pile_view: PileView,
    /// Whether every pile's field is baked every frame.
    pub(crate) pile_rebake: bool,
    /// How fast the materials are uploaded.
    pub(crate) upload: UploadRate,
}

/// The settings, read from the environment the first time.
pub(crate) fn get() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(Settings::from_env)
}

impl Settings {
    fn from_env() -> Self {
        Self {
            scene: choice(
                "SHADOWS_SCENE",
                Scene::Room,
                &[("room", Scene::Room), ("mall", Scene::Mall), ("piles", Scene::Piles)],
            ),
            edges: flag("SHADOWS_EDGES"),
            flashlight: flag("SHADOWS_FLASHLIGHT"),
            pile_half: choice("SHADOWS_PILE_RES", false, &[("full", false), ("half", true)]),
            pile_view: choice(
                "SHADOWS_PILE_VIEW",
                PileView::Off,
                &[("steps", PileView::Steps), ("classes", PileView::Classes), ("capped", PileView::Capped)],
            ),
            pile_rebake: flag("SHADOWS_PILE_REBAKE"),
            upload: upload_rate("SHADOWS_UPLOAD"),
        }
    }
}

/// Whether variable `name` is set, to anything.
fn flag(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// The value variable `name` had when a web build was made, for those that
/// can be set that way.
fn built_with(name: &str) -> Option<String> {
    let value = match name {
        "SHADOWS_SCENE" => option_env!("SHADOWS_SCENE"),
        "SHADOWS_UPLOAD" => option_env!("SHADOWS_UPLOAD"),
        _ => None,
    };
    value.filter(|_| cfg!(target_arch = "wasm32")).map(str::to_owned)
}

/// The default upload rate, or as many KiB a second as variable `name` says.
/// Anything but a positive number is logged, and the default used.
fn upload_rate(name: &str) -> UploadRate {
    let Some(value) = std::env::var(name).ok().or_else(|| built_with(name)) else { return UploadRate::default() };
    match value.parse::<u32>() {
        // With no overhead, so that a slow rate is all spent on what shows.
        Ok(kib) if kib > 0 => {
            UploadRate { bytes_per_second: u64::from(kib) << 10, write_overhead: 0, ..UploadRate::default() }
        }
        _ => {
            log::warn!("shadows: {name} {value:?} isn't a positive number of KiB a second");
            UploadRate::default()
        }
    }
}

/// The value of `choices` variable `name` names, or `default` when it's
/// unset or names none of them, which is logged.
fn choice<T: Copy>(name: &str, default: T, choices: &[(&str, T)]) -> T {
    let Some(value) = std::env::var(name).ok().or_else(|| built_with(name)) else {
        return default;
    };
    if let Some(&(_, chosen)) = choices.iter().find(|(key, _)| *key == value) {
        return chosen;
    }
    let names: Vec<&str> = choices.iter().map(|(key, _)| *key).collect();
    log::warn!("shadows: {name} {value:?} isn't one of {}", names.join(", "));
    default
}

/// The framebuffer sizing `SHADOWS_SIZING` asks for: `fixed`, GEEB's
/// default 640×360, or a render scale, the window's size times it. Without
/// it, render scale 1, the display's own resolution.
///
/// Apart from [`Settings`], as the cart's `prepare` needs it to configure
/// GEEB, which installs its logger after: a value it can't use is logged
/// to standard error itself.
pub(crate) fn sizing() -> FramebufferSizing {
    let window = |render_scale| FramebufferSizing::Window { render_scale };
    match std::env::var("SHADOWS_SIZING").as_deref() {
        Err(_) => window(1.0),
        Ok("fixed") => FramebufferSizing::default(),
        Ok(value) => match value.parse::<f32>() {
            Ok(scale) if scale.is_finite() && scale > 0.0 => window(scale),
            _ => {
                eprintln!("shadows: SHADOWS_SIZING {value:?} isn't fixed or a positive render scale");
                window(1.0)
            }
        },
    }
}
