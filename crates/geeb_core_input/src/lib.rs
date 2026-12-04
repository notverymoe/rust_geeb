//! Input for GEEB: raw events from every device, and the controller carts
//! read.
//!
//! This crate owns the raw event types ([`backend`]), the gamepad backend
//! built on gilrs ([`gilrs`]), the [`InputManager`] that receives every raw
//! event, and the [`Controller`] snapshot carts read each tick.
//!
//! It deliberately has no windowing dependency. The runtime (`geeb`)
//! translates its window's keyboard, mouse and focus events into
//! [`BackendEvent`](backend::BackendEvent)s, polls the gamepad
//! backend itself, and hands everything to the manager in any order. Other
//! backends, such as Android's, produce the same raw events without
//! depending on `geeb`.
//!
//! # Event layers
//!
//! 1. Backends emit raw events tagged by source: a pad by ID, the keyboard,
//!    the mouse, and focus. They translate and nothing more.
//! 2. A mapping stage per player (`mapping`) applies all configuration
//!    (bindings, deadzones, curves and the like) and keeps each source's
//!    state as events arrive. Raw events are routed to a player by device
//!    before it.
//! 3. Each tick, the same stage integrates that state into a
//!    [`Controller`].
//!
//! Only the first layer is in use so far: the manager receives raw events
//! and logs them. The mapping stage is built and tested, but isn't wired
//! into the manager yet.

#![forbid(unsafe_code)]
// Temp options during development
#![allow(unreachable_pub)]
#![allow(missing_docs)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(dead_code)]
#![allow(clippy::empty_structs_with_brackets)]

pub mod backend;

pub mod gilrs;

mod manager;
pub use manager::InputManager;

mod mapping;

mod controller;
pub use controller::{Axis, Axis2, Controller, Cursor, Digital, Modular, ModularMode, Pad};
