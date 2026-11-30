//! GEEB's default logger, and the panic hook for web.
//!
//! GEEB's own records (targets in `geeb` and the `geeb_*` crates) can be
//! made more or less verbose than everything else, so GEEB's traces can be
//! read without wgpu's and winit's. On native, set the `GEEB_LOG`
//! environment variable to a level (`GEEB_LOG=trace`). On web, add a
//! `geeb_log` query parameter to the page's URL (`?geeb_log=trace`). Every
//! other target stays at [`DEFAULT_LEVEL`].

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use std::io::Write as _;
use std::sync::OnceLock;

use log::{Level, LevelFilter, Log, Metadata, Record};

/// The maximum level recorded when GEEB's own logger is installed, for every
/// target, and for GEEB's own unless `GEEB_LOG` or `geeb_log` says
/// otherwise.
const DEFAULT_LEVEL: LevelFilter = LevelFilter::Info;

/// The environment variable that sets the level for GEEB's own targets on
/// native.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
const LEVEL_VARIABLE: &str = "GEEB_LOG";

/// The URL query parameter that sets the level for GEEB's own targets on
/// web.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
const LEVEL_PARAMETER: &str = "geeb_log";

/// Writes log records to stderr on native and to the browser console on web.
struct GeebLogger {
    /// The maximum level recorded for GEEB's own targets.
    geeb_level: LevelFilter,
}

impl GeebLogger {
    /// Returns the maximum level recorded for `target`.
    fn level_for(&self, target: &str) -> LevelFilter {
        if is_geeb_target(target) {
            self.geeb_level
        } else {
            DEFAULT_LEVEL
        }
    }
}

impl Log for GeebLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level_for(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        // `log::max_level()` is set to the more verbose of the two levels, so
        // records for the other targets still have to be filtered here.
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!("[{} {}] {}", record.level(), record.target(), record.args());
        write_line(record.level(), &line);
    }

    fn flush(&self) {}
}

/// Returns whether `target` belongs to GEEB: the `geeb` crate or one of its
/// modules, or a `geeb_*` crate such as `geeb_wgpu`.
///
/// Targets default to the module path, so this matches whole path segments:
/// a crate that merely starts with "geeb" doesn't count.
fn is_geeb_target(target: &str) -> bool {
    target == "geeb" || target.starts_with("geeb::") || target.starts_with("geeb_")
}

/// Returns the raw level requested for GEEB's own targets, from the
/// `GEEB_LOG` environment variable, if it's set.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn requested_level() -> Option<String> {
    std::env::var(LEVEL_VARIABLE).ok()
}

/// Returns the raw level requested for GEEB's own targets, from the page's
/// `geeb_log` query parameter, if it's there.
///
/// Levels are plain ASCII words, so the value isn't percent-decoded.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn requested_level() -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    search.trim_start_matches('?').split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == LEVEL_PARAMETER).then(|| value.to_owned())
    })
}

/// Writes one formatted record to stderr.
///
/// A failed write is ignored, because a logger mustn't panic: it may already
/// be running inside a panic.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn write_line(_level: Level, line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Writes one formatted record to the browser console.
///
/// Each record goes to the console method for its level, so the console's
/// own level filters apply.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn write_line(level: Level, line: &str) {
    let line = wasm_bindgen::JsValue::from_str(line);
    match level {
        Level::Error => web_sys::console::error_1(&line),
        Level::Warn => web_sys::console::warn_1(&line),
        Level::Info => web_sys::console::info_1(&line),
        Level::Debug | Level::Trace => web_sys::console::debug_1(&line),
    }
}

/// Installs GEEB's logger, unless a logger is already installed.
///
/// Carts that want their own logger install it in `prepare`, which runs
/// first. The maximum level is only set when GEEB's logger is installed, so
/// a cart's logger keeps the level it chose.
///
/// GEEB's own targets use the level from `GEEB_LOG` (native) or `geeb_log`
/// (web), and [`DEFAULT_LEVEL`] if it's missing or isn't a level. An
/// unrecognised value is reported as a warning once the logger is installed.
pub(crate) fn install_logger() {
    static LOGGER: OnceLock<GeebLogger> = OnceLock::new();

    let requested = requested_level();
    let parsed = requested.as_deref().map(str::parse::<LevelFilter>);
    let geeb_level = match parsed {
        Some(Ok(level)) => level,
        Some(Err(_)) | None => DEFAULT_LEVEL,
    };

    let logger = LOGGER.get_or_init(|| GeebLogger { geeb_level });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(DEFAULT_LEVEL.max(geeb_level));
        if let (Some(raw), Some(Err(_))) = (&requested, &parsed) {
            log::warn!("ignoring GEEB log level {raw:?}: expected off, error, warn, info, debug or trace");
        }
    }
}

/// Sends panic messages to the browser console.
///
/// On web the default hook writes to stderr, which goes nowhere, so without
/// this a panic shows up only as `unreachable executed`. `console.error` also
/// captures the JavaScript stack, which includes the wasm frames.
///
/// This replaces any hook that's already installed. It's installed before
/// the cart's `prepare`, so a cart that installs its own hook there replaces
/// this one.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&info.to_string().into());
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GEEB's crates and their modules count, matched by whole segment.
    #[test]
    fn geeb_targets() {
        for target in ["geeb", "geeb::runtime", "geeb_wgpu", "geeb_wgpu::surface"] {
            assert!(is_geeb_target(target), "{target}");
        }
        for target in ["wgpu_core::device", "winit", "geebish", "diagnostics"] {
            assert!(!is_geeb_target(target), "{target}");
        }
    }

    /// GEEB's targets use their own level, and everything else the default.
    #[test]
    fn level_by_target() {
        let logger = GeebLogger { geeb_level: LevelFilter::Trace };
        assert_eq!(logger.level_for("geeb_wgpu::surface"), LevelFilter::Trace);
        assert_eq!(logger.level_for("wgpu_core::device"), DEFAULT_LEVEL);
    }
}
