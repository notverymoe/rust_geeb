//! GEEB's jobs: async work, such as loading, that runs while the cart
//! carries on, natively on worker threads and on web on the main thread
//! between frames.
//!
//! It owns the two runners, the cart's handles with their tick delay, and
//! the `Tick` that times them. It depends on no other GEEB crate: `geeb`
//! holds the [`Jobs`], advances its tick and raises its panics, and carts
//! reach it through `geeb`'s context.

#![forbid(unsafe_code)]

mod common;
mod native;
mod web;

pub use common::{
    JobCtx, JobHandle, JobSet, Jobs, JobsSettings, RecvError, SubJobHandle, SubJobSet, Tick, join_all, yield_if_due,
};
