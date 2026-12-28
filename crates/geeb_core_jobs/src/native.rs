//! The native side: the runner whose worker threads run jobs.

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod backend;
