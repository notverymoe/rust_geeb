//! Running the cart without a person at the screen, natively: scripted
//! frame capture, to check images against each other, and benchmarking, to
//! compare frame times. Each takes over from the controls, steps through
//! the scene's viewpoints, and exits when done.
//!
//! - [`capture`], with `SHADOWS_CAPTURE`: each viewpoint saved as a PNG.
//! - [`bench`](mod@bench), with `SHADOWS_BENCH`: each viewpoint held and
//!   its frame times logged, with the GPU's time per pass.
//!
//! Capture wins if both are set. Both choose viewpoints the same way, with
//! `SHADOWS_VIEWPOINTS`.

pub(crate) mod bench;
pub(crate) mod capture;
