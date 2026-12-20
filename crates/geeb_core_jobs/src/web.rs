//! The web side: the runner that drains jobs on the main thread, and the
//! budget that paces its drains.

#[cfg(any(test, all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod budget;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) mod backend;
