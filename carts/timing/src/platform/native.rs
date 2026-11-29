//! Native: there are no browser frame times, and the samples are written to
//! a file under [`OUTPUT_DIR`].

use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use super::FrameTimes;

/// The platform's name, for the file name.
pub(crate) const NAME: &str = "native";

/// Where the samples are written, relative to the working directory. Run
/// from the repository root, it's inside `target/`, which git ignores.
const OUTPUT_DIR: &str = "target/timing";

/// Reads nothing: the frame times it reads on web only exist in a browser.
pub(crate) struct FrameClock;

impl FrameClock {
    /// Creates the clock.
    pub(crate) const fn new() -> Self {
        Self
    }

    /// Returns no times.
    #[expect(clippy::unused_self, reason = "matches the web version, which reads its callback's timestamp")]
    pub(crate) const fn read(&self) -> FrameTimes {
        FrameTimes { timeline: None, raf: None }
    }
}

/// Returns the wall-clock time in whole seconds since the Unix epoch, or 0
/// if the clock is set before it.
pub(crate) fn stamp() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Writes the samples to `name` under [`OUTPUT_DIR`], creating it if needed,
/// and returns where they went.
pub(crate) fn save(name: &str, contents: &str) -> Result<String, String> {
    let dir = Path::new(OUTPUT_DIR);
    fs::create_dir_all(dir).map_err(|err| format!("couldn't create {}: {err}", dir.display()))?;
    let path = dir.join(name);
    fs::write(&path, contents).map_err(|err| format!("couldn't write {}: {err}", path.display()))?;
    Ok(format!("written to {}", path.display()))
}
