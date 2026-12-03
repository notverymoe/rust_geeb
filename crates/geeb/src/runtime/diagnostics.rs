//! Diagnostics: requests that make the runtime go through its failure and
//! recovery paths on purpose, so a diagnostic cart can test them.

mod startup;
pub use startup::*;

mod requests;
pub use requests::*;
