//! GEEB's default logger, and the panic hook for web.

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use std::io::Write as _;

use log::{Level, LevelFilter, Log, Metadata, Record};

/// The maximum level recorded when GEEB's own logger is installed.
const DEFAULT_LEVEL: LevelFilter = LevelFilter::Info;

/// Writes log records to stderr on native and to the browser console on web.
struct GeebLogger;

impl Log for GeebLogger {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        // The `log` macros already filter by `log::max_level()`.
        true
    }

    fn log(&self, record: &Record<'_>) {
        let line = format!("[{} {}] {}", record.level(), record.target(), record.args());
        write_line(record.level(), &line);
    }

    fn flush(&self) {}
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
pub(crate) fn install_logger() {
    static LOGGER: GeebLogger = GeebLogger;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(DEFAULT_LEVEL);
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
