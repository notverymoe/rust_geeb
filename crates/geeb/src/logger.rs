//! GEEB's default logger, and the panic hook for web.
//!
//! Three levels, each a single level name such as `debug`:
//!
//! - **The base**, for every target: `RUST_LOG` on native, `?rust_log=` on
//!   web, and [`DEFAULT_LEVEL`] without either.
//! - **GEEB's own targets** (`geeb` and the `geeb_*` crates): `GEEB_LOG`
//!   or `?geeb_log=`, so GEEB's traces can be read without wgpu's and
//!   winit's.
//! - **The cart's targets** (its crate and modules): `CART_LOG` or
//!   `?cart_log=`, so a cart's debug records can be read on their own.
//!
//! GEEB's and the cart's levels fall back to the base, and can be set above
//! or below it. `RUST_LOG` takes a level only, not `env_logger`'s per-target
//! form. A value that isn't a level is reported once the logger is
//! installed, and ignored.

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use std::io::Write as _;
use std::sync::OnceLock;

use log::{Level, LevelFilter, Log, Metadata, Record};

/// The base level when `RUST_LOG` or `rust_log` doesn't set one.
const DEFAULT_LEVEL: LevelFilter = LevelFilter::Info;

/// The three levels' sources: environment variables on native, and URL
/// query parameters on web.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
const SOURCES: Sources = Sources { base: "RUST_LOG", geeb: "GEEB_LOG", cart: "CART_LOG" };
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
const SOURCES: Sources = Sources { base: "rust_log", geeb: "geeb_log", cart: "cart_log" };

/// Where each level is read from.
struct Sources {
    base: &'static str,
    geeb: &'static str,
    cart: &'static str,
}

/// Writes log records to stderr on native and to the browser console on web.
struct GeebLogger {
    /// The maximum level recorded for targets neither GEEB's nor the cart's.
    base: LevelFilter,
    /// The maximum level recorded for GEEB's own targets.
    geeb: LevelFilter,
    /// The maximum level recorded for the cart's targets.
    cart: LevelFilter,
    /// The cart's crate name, which its targets start with.
    cart_crate: &'static str,
}

impl GeebLogger {
    /// Returns the maximum level recorded for `target`.
    fn level_for(&self, target: &str) -> LevelFilter {
        if is_geeb_target(target) {
            self.geeb
        } else if is_under(target, self.cart_crate) {
            self.cart
        } else {
            self.base
        }
    }
}

impl Log for GeebLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= self.level_for(metadata.target())
    }

    fn log(&self, record: &Record<'_>) {
        // `log::max_level()` is set to the most verbose of the three levels, so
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
/// modules, or a `geeb_*` crate such as `geeb_core_wgpu`.
///
/// Targets default to the module path, so this matches whole path segments:
/// a crate that merely starts with "geeb" doesn't count.
fn is_geeb_target(target: &str) -> bool {
    is_under(target, "geeb") || target.starts_with("geeb_")
}

/// Returns whether `target` is `path` or a module under it, matching whole
/// path segments.
fn is_under(target: &str, path: &str) -> bool {
    target.strip_prefix(path).is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// Returns the raw value of the environment variable `name`, if it's set.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) fn requested(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Returns the raw value of the page's query parameter `name`, if it's
/// there.
///
/// Levels and the other values read this way are plain ASCII, so the value
/// isn't percent-decoded.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) fn requested(name: &str) -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    search.trim_start_matches('?').split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| value.to_owned())
    })
}

/// A level read from `name`: `Ok(None)` if it's missing, `Err` with the
/// raw value if it isn't a level.
fn read_level(name: &str) -> Result<Option<LevelFilter>, String> {
    requested(name).map_or(Ok(None), |raw| raw.parse().map(Some).map_err(|_| raw))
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
/// `cart_module` is a module path in the cart's crate, as `geeb_main!`
/// passes it; its first segment is the crate name the cart's targets start
/// with. The levels come from the sources in the module docs. Each value
/// that isn't a level is reported as a warning once the logger is
/// installed.
pub(crate) fn install_logger(cart_module: &'static str) {
    static LOGGER: OnceLock<GeebLogger> = OnceLock::new();

    let mut ignored = Vec::new();
    let mut level = |name: &'static str, fallback: LevelFilter| {
        read_level(name)
            .unwrap_or_else(|raw| {
                ignored.push((name, raw));
                None
            })
            .unwrap_or(fallback)
    };
    let base = level(SOURCES.base, DEFAULT_LEVEL);
    let geeb = level(SOURCES.geeb, base);
    let cart = level(SOURCES.cart, base);
    let cart_crate = cart_module.split("::").next().unwrap_or(cart_module);

    let logger = LOGGER.get_or_init(|| GeebLogger { base, geeb, cart, cart_crate });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(base.max(geeb).max(cart));
        for (name, raw) in ignored {
            log::warn!("ignoring {name} {raw:?}: expected off, error, warn, info, debug or trace");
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
        for target in ["geeb", "geeb::runtime", "geeb_core_wgpu", "geeb_core_wgpu::surface"] {
            assert!(is_geeb_target(target), "{target}");
        }
        for target in ["wgpu_core::device", "winit", "geebish", "diagnostics"] {
            assert!(!is_geeb_target(target), "{target}");
        }
    }

    /// GEEB's targets and the cart's use their own levels, and everything
    /// else the base.
    #[test]
    fn level_by_target() {
        let logger = GeebLogger {
            base: LevelFilter::Warn,
            geeb: LevelFilter::Trace,
            cart: LevelFilter::Debug,
            cart_crate: "shadows",
        };
        assert_eq!(logger.level_for("geeb_core_wgpu::surface"), LevelFilter::Trace);
        assert_eq!(logger.level_for("shadows"), LevelFilter::Debug);
        assert_eq!(logger.level_for("shadows::moving"), LevelFilter::Debug);
        assert_eq!(logger.level_for("shadows_extra"), LevelFilter::Warn);
        assert_eq!(logger.level_for("wgpu_core::device"), LevelFilter::Warn);
    }

    /// The cart's targets match its crate by whole segment.
    #[test]
    fn cart_targets() {
        assert!(is_under("shadows", "shadows"));
        assert!(is_under("shadows::capture", "shadows"));
        assert!(!is_under("shadowsx", "shadows"));
        assert!(!is_under("other::shadows", "shadows"));
    }
}
