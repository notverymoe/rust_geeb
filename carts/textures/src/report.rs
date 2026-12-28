//! What a case came to, and the table of them all.

use std::fmt::Write;

use geeb::{time::Duration, wgpu};

use crate::load::{Loaded, Phase};

/// What one load took, its upload included.
pub(crate) struct Sample {
    pub(crate) read: Phase,
    pub(crate) decode: Phase,
    pub(crate) copy: Phase,
    pub(crate) upload: Duration,
}

/// What a texture is, for its row.
pub(crate) struct Description {
    format: wgpu::TextureFormat,
    size: [u32; 3],
    mip_levels: u32,
    file_bytes: usize,
}

impl From<&Loaded> for Description {
    fn from(loaded: &Loaded) -> Self {
        let &Loaded { format, size, mip_levels, file_bytes, .. } = loaded;
        Self { format, size, mip_levels, file_bytes }
    }
}

/// The times between ticks, with nothing loading and while a case loaded.
#[derive(Default)]
pub(crate) struct Gaps {
    pub(crate) idle: Vec<Duration>,
    pub(crate) loading: Vec<Duration>,
}

impl Gaps {
    /// Returns the longest gap while loading, how many were late, and the usual and longest with nothing loading.
    ///
    /// A gap is late if it's half as long again as the usual one, which on a fixed refresh rate is a missed frame.
    fn summary(&self) -> (Duration, usize, Duration, Duration) {
        let usual = median(self.idle.iter().copied());
        let longest = |gaps: &[Duration]| gaps.iter().copied().max().unwrap_or_default();
        let (worst, worst_idle) = (longest(&self.loading), longest(&self.idle));
        let late = self.loading.iter().filter(|&&gap| gap > usual * 3 / 2).count();
        (worst, late, usual, worst_idle)
    }
}

/// Returns the heading of the table.
pub(crate) fn heading() -> String {
    let line = |name: &str, columns: [&str; 12], last: &str| {
        let [file, read, decode, busy, first, later, copy, upload, worst, usual, idle, late] = columns;
        format!(
            "     {name:<32} {file:>8} | {read:>7} {decode:>7} {busy:>7} {first:>7} {later:>7} {copy:>7} {upload:>7} | \
             {worst:>7} {usual:>7} {idle:>7} {late:>9} | {last}"
        )
    };
    // The longest poll is split because decoders build tables, and browsers compile them, the first time they run.
    let above =
        ["file", "read", "decode", "of it", "longest", "poll,", "copy", "upload", "worst", "usual", "worst", "late of"];
    let below = ["KiB", "", "", "busy", "1st", "later", "", "", "gap", "idle", "idle", "all gaps"];
    [line("", above, ""), line("medians, in ms", below, "texture")].join("\n")
}

/// Returns the row of a case that made a texture. Times are the medians of its loads, but for the longest polls, which are
/// the first load's and the longest of the rest.
pub(crate) fn row(name: &str, texture: &Description, samples: &[Sample], gaps: &Gaps) -> String {
    let middle = |time: fn(&Sample) -> Duration| millis(median(samples.iter().map(time)));
    let longest = |samples: &[Sample]| {
        let polls = samples.iter().map(|sample| sample.decode.longest_poll.max(sample.copy.longest_poll));
        millis(polls.max().unwrap_or_default())
    };
    let (first, later) = samples.split_at(1.min(samples.len()));
    let (worst, late, usual, worst_idle) = gaps.summary();
    let [width, height, layers] = texture.size;
    let mut row = format!("{name:<32} {:>8} |", texture.file_bytes.div_ceil(1024));
    for time in [
        middle(|sample| sample.read.elapsed),
        middle(|sample| sample.decode.elapsed),
        middle(|sample| sample.decode.busy),
        longest(first),
        longest(later),
        middle(|sample| sample.copy.elapsed),
        middle(|sample| sample.upload),
    ] {
        let _ = write!(row, " {time:>7.1}");
    }
    let _ = write!(
        row,
        " | {:>7.1} {:>7.1} {:>7.1} {:>9} | {:?} {width}×{height}×{layers}, mips: {}",
        millis(worst),
        millis(usual),
        millis(worst_idle),
        format!("{late}/{}", gaps.loading.len()),
        texture.format,
        texture.mip_levels,
    );
    row
}

/// Returns the middle one of these, or zero if there are none.
fn median(times: impl Iterator<Item = Duration>) -> Duration {
    let mut times: Vec<_> = times.collect();
    times.sort_unstable();
    times.get(times.len() / 2).copied().unwrap_or_default()
}

/// Returns a time in milliseconds.
pub(crate) fn millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_gaps_are_judged_by_the_usual_one() {
        let gaps = |times: &[u64]| times.iter().copied().map(Duration::from_millis).collect();
        // One slow frame before the load doesn't change what's usual.
        let gaps = Gaps { idle: gaps(&[10, 10, 90, 10, 10]), loading: gaps(&[10, 15, 16, 40]) };
        let expected = (Duration::from_millis(40), 2, Duration::from_millis(10), Duration::from_millis(90));
        assert_eq!(gaps.summary(), expected);
        assert_eq!(Gaps::default().summary(), (Duration::ZERO, 0, Duration::ZERO, Duration::ZERO));
    }
}
