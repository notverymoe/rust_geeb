//! Decoding through the browser, with its `ImageDecoder`.
//!
//! The browser decodes off the main thread, which is the only one a web build has, so an image costs a tenth or less
//! of what its Rust decoder does. It only takes some images ([`choice`]), and anything it turns down goes to the Rust
//! decoder instead, so it never decides whether an image loads.
//!
//! A decoded image stays in the browser until the load's last step, which copies its pixels out. Neither it nor the
//! browser's promises can be sent between threads, which a job's contents have to be, so they're kept in a thread-local
//! and jobs hold a key to them ([`image`]).

// Only the web build uses it, but its tests run natively too.
#[cfg(any(test, all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod choice;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod bindings;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) mod image;
