//! Diagnostics: requests that make the runtime go through its failure and
//! recovery paths on purpose, so a diagnostic cart can test them.

mod fixed_dt;
pub(crate) use fixed_dt::{game_dt, requested_fixed_dt};

mod frame_time_log;
pub(crate) use frame_time_log::FrameTimeLog;

mod script;
pub(crate) use script::{InputScript, requested_input_script};

mod startup;
pub use startup::*;

mod requests;
pub use requests::*;
