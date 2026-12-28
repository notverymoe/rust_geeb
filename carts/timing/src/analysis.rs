//! Flags the samples once the run is over, and summarises the run.
//!
//! # The flags
//!
//! Only runs that acquired are judged, by their interval: the time since
//! the previous such run's acquire.
//!
//! - **`warmup`:** the typical interval isn't known yet.
//! - **`after_tick`:** a fallback tick came between this run and the
//!   previous one, so the interval spans redraws that stopped. It isn't
//!   judged further.
//! - **`slow`:** the interval is over 1.5 typical intervals, hitch
//!   compensation's slow test.
//! - **`burst`:** the interval is under 0.75 typical intervals, within four
//!   intervals of a slow one or of the loop falling behind: a catch-up frame.
//!   Falling behind is the drift passing half a typical interval, so a
//!   slowdown spread over several frames counts too.
//! - **`stall`:** the interval, the acquire or the previous present took
//!   longer than `max_dt`.
//!
//! The typical interval is worked out as the cart keeps it live (see
//! [`Typical`]), except that burst intervals don't feed it here. The cart
//! only uses its own to size disruptions, which come long after a burst has
//! settled. These flags are for finding events in the samples, not hitch
//! compensation itself, which would replay over the raw columns.
//!
//! # Lateness and drift
//!
//! Both add each interval's excess over the typical interval, less a drain
//! of 5% of it, and never drop below zero. Both start over after a fallback
//! tick and when the typical interval restarts.
//!
//! - **The drift** is what actually happened, and feeds the `burst` flag.
//! - **Lateness** is hitch compensation's, written to the samples file: it
//!   also resets on a run that waited at least 5% of the typical interval,
//!   because a loop that waits on the display isn't behind it. Where the two
//!   differ, hitch compensation saw the loop waiting while it was in fact
//!   behind.

use std::fmt::{self, Display, Write as _};

use geeb::time::Duration;

use crate::{
    MAX_DT,
    disrupt::Event,
    sample::{RunKind, Sample},
};

#[cfg(test)]
mod tests;

/// How many typical intervals an interval has to exceed to count as slow,
/// as in hitch compensation.
const SLOW_FACTOR: f64 = 1.5;

/// How many typical intervals an interval has to stay under to count as a
/// catch-up frame.
const SHORT_FACTOR: f64 = 0.75;

/// How many intervals after a slow one, or after the loop falls behind, a
/// short one still counts as part of a burst.
const BURST_WINDOW: u32 = 4;

/// How far behind, in typical intervals, the drift has to put the loop for
/// the short intervals that follow to count as a burst.
const BEHIND_FACTOR: f64 = 0.5;

/// The drain per interval of lateness and the drift, in typical intervals,
/// as in hitch compensation.
const DRAIN_FACTOR: f64 = 0.05;

/// How long a wait has to be, in typical intervals, to reset hitch
/// compensation's lateness.
const RESET_FACTOR: f64 = 0.05;

/// How long a wait has to be, in typical intervals, for the loop to count
/// as waiting, as hitch compensation's pacing gate counts it.
const WAITING_FACTOR: f64 = 0.5;

/// How many runs each disruption's line in the summary shows, beyond its
/// own frames.
const EPISODE_RUNS: usize = 8;

/// How many spontaneous slow intervals the summary lists one by one.
const LISTED: usize = 10;

/// The typical interval between drawing runs: an exponentially weighted
/// moving average, weight 1/8, that slow intervals don't feed, so a hitch
/// can't hide the next one.
///
/// Three slow intervals in a row mean the rate dropped, so it starts over.
/// It's known once eight intervals have fed it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Typical {
    /// The average so far, or `None` before the first interval.
    average: Option<Duration>,

    /// How many intervals have fed the average since it started.
    seen: u32,

    /// How many slow intervals have come in a row.
    slow_in_a_row: u32,
}

impl Typical {
    /// How many intervals have to feed the average before it's known.
    const WARM: u32 = 8;

    /// Returns the typical interval, once it's known.
    pub(crate) const fn get(&self) -> Option<Duration> {
        if self.seen >= Self::WARM { self.average } else { None }
    }

    /// Feeds one interval, unless it's slow.
    pub(crate) fn observe(&mut self, interval: Duration) {
        let slow = self.average.is_some_and(|average| interval > average.mul_f64(SLOW_FACTOR));
        if slow {
            self.slow_in_a_row += 1;
            if self.slow_in_a_row >= 3 {
                *self = Self::default();
            }
            return;
        }
        self.slow_in_a_row = 0;
        self.seen += 1;
        self.average = Some(self.average.map_or(interval, |average| average * 7 / 8 + interval / 8));
    }
}

/// A set of flags on one run. See the module documentation for what each
/// means.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flags(u8);

impl Flags {
    pub(crate) const WARMUP: Self = Self(1);
    pub(crate) const AFTER_TICK: Self = Self(1 << 1);
    pub(crate) const SLOW: Self = Self(1 << 2);
    pub(crate) const BURST: Self = Self(1 << 3);
    pub(crate) const STALL: Self = Self(1 << 4);

    /// Each flag, with its name in the samples file and its letter in the
    /// summary.
    const ALL: [(Self, &str, char); 5] = [
        (Self::WARMUP, "warmup", 'W'),
        (Self::AFTER_TICK, "after_tick", 'T'),
        (Self::SLOW, "slow", 'S'),
        (Self::BURST, "burst", 'B'),
        (Self::STALL, "stall", 'X'),
    ];

    /// Returns whether every flag in `other` is set.
    pub(crate) const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Returns whether no flag is set.
    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Sets the flags in `other`.
    const fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Returns the set flags' letters, for the summary.
    fn letters(self) -> String {
        Self::ALL.iter().filter(|(flag, ..)| self.contains(*flag)).map(|&(.., letter)| letter).collect()
    }
}

impl Display for Flags {
    /// Writes the set flags' names, separated by spaces.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = Self::ALL.iter().filter(|(flag, ..)| self.contains(*flag)).map(|(_, name, _)| name);
        if let Some(first) = names.next() {
            f.write_str(first)?;
            for name in names {
                write!(f, " {name}")?;
            }
        }
        Ok(())
    }
}

/// What the analysis works out for one run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Derived {
    /// The time since the previous drawing run's acquire, for a run that
    /// acquired after another that did.
    pub(crate) interval: Option<Duration>,

    /// The typical interval before this run, once it's known.
    pub(crate) typical: Option<Duration>,

    /// Hitch compensation's lateness after this run: how far the loop had
    /// fallen behind the display, less the drain, unless it waited (see the
    /// module documentation).
    pub(crate) late: Duration,

    /// The run's flags.
    pub(crate) flags: Flags,
}

/// Works out each sample's interval, typical interval, lateness and flags,
/// in order.
pub(crate) fn analyse(samples: &[Sample]) -> Vec<Derived> {
    let mut typical = Typical::default();
    let mut late = Duration::ZERO;
    let mut drift = Duration::ZERO;
    let mut previous: Option<Duration> = None;
    let mut after_tick = false;
    let mut since_behind: Option<u32> = None;

    samples
        .iter()
        .map(|sample| {
            let mut derived = Derived::default();
            let Some(timing) = sample.timing else {
                // Only the fallback tick has no readings. The next interval spans
                // it.
                after_tick = true;
                return derived;
            };
            let spans_tick = std::mem::take(&mut after_tick);
            derived.interval = previous.map(|previous| timing.acquired.saturating_sub(previous));
            derived.typical = typical.get();
            previous = Some(timing.acquired);

            // An interval across a fallback tick is always over `max_dt`, since
            // the tick only runs once redraws have stopped for that long, so only
            // the acquire and the present count there.
            let blocked = (!spans_tick && derived.interval.is_some_and(|interval| interval > MAX_DT))
                || timing.acquired.saturating_sub(timing.redraw_requested) > MAX_DT
                || timing.present.is_some_and(|present| present.took > MAX_DT);
            if blocked {
                derived.flags.insert(Flags::STALL);
            }

            let Some(interval) = derived.interval else { return derived };
            if spans_tick {
                derived.flags.insert(Flags::AFTER_TICK);
                late = Duration::ZERO;
                drift = Duration::ZERO;
                since_behind = None;
                return derived;
            }

            match derived.typical {
                None => {
                    // Before the typical interval is known, and while it restarts,
                    // there's nothing to be late against.
                    derived.flags.insert(Flags::WARMUP);
                    late = Duration::ZERO;
                    drift = Duration::ZERO;
                }
                Some(average) => {
                    let slow = interval > average.mul_f64(SLOW_FACTOR);
                    if slow {
                        derived.flags.insert(Flags::SLOW);
                    }
                    if interval < average.mul_f64(SHORT_FACTOR) && since_behind.is_some_and(|runs| runs < BURST_WINDOW)
                    {
                        derived.flags.insert(Flags::BURST);
                    }

                    let excess =
                        |so_far: Duration| (so_far + interval).saturating_sub(average + average.mul_f64(DRAIN_FACTOR));
                    drift = excess(drift);
                    let waited = sample.wait().is_some_and(|wait| wait >= average.mul_f64(RESET_FACTOR));
                    late = if waited { Duration::ZERO } else { excess(late) };

                    let behind = slow || drift > average.mul_f64(BEHIND_FACTOR);
                    since_behind = if behind { Some(0) } else { since_behind.map(|runs| runs.saturating_add(1)) };
                }
            }

            // Catch-up frames would drag the average down, as floored ticks would
            // hitch compensation's, so they don't feed it.
            if !derived.flags.contains(Flags::BURST) {
                typical.observe(interval);
            }
            derived.late = late;
            derived
        })
        .collect()
}

/// A disruption, and the runs its line in the summary shows.
struct Episode {
    /// The disruption's first frame.
    event: Event,

    /// The indices of the runs that acquired, from the disruption's first
    /// frame on.
    runs: Vec<usize>,
}

/// Returns each disruption in the samples, with its frames and the runs
/// that follow them.
fn episodes(samples: &[Sample]) -> Vec<Episode> {
    samples
        .iter()
        .enumerate()
        .filter_map(|(start, sample)| {
            let event = sample.event.filter(|event| event.frame == 0)?;
            let length = event.disruption.frames() as usize + EPISODE_RUNS;
            let runs = (start..samples.len()).filter(|&index| samples[index].timing.is_some()).take(length).collect();
            Some(Episode { event, runs })
        })
        .collect()
}

/// Summarises the run, one line per entry, for the log.
pub(crate) fn summarise(samples: &[Sample], derived: &[Derived]) -> Vec<String> {
    let episodes = episodes(samples);
    let mut in_episode = vec![false; samples.len()];
    for &index in episodes.iter().flat_map(|episode| &episode.runs) {
        in_episode[index] = true;
    }

    // Steady runs: judged, unflagged, and clear of every disruption.
    let steady: Vec<usize> = (0..samples.len())
        .filter(|&index| !in_episode[index] && derived[index].interval.is_some() && derived[index].flags.is_empty())
        .collect();

    let mut lines = vec![counts(samples)];
    lines.push(spread("steady intervals", steady.iter().filter_map(|&index| derived[index].interval).collect()));
    lines.push(format!(
        "typical interval at the end: {}",
        derived.iter().rev().find_map(|derived| derived.typical).map_or_else(|| "unknown".to_owned(), millis),
    ));
    lines.push(spread(
        "acquires, from RedrawRequested, on steady runs",
        steady
            .iter()
            .filter_map(|&index| {
                samples[index].timing.map(|timing| timing.acquired.saturating_sub(timing.redraw_requested))
            })
            .collect(),
    ));
    lines.push(spread(
        "presents",
        samples.iter().filter_map(|sample| sample.timing?.present.map(|present| present.took)).collect(),
    ));
    lines.push(spread("waits on steady runs", steady.iter().filter_map(|&index| samples[index].wait()).collect()));
    lines.push(waiting(samples, derived, &steady));
    lines.extend(slow_intervals(samples, derived, &in_episode));
    lines.push(bursts(derived, &in_episode));
    lines.push(stalls(derived));
    for episode in &episodes {
        lines.push(describe(episode, samples, derived));
    }
    lines.push(game_time(samples));
    lines.extend(web(samples, derived));
    lines
}

/// Counts the runs by kind.
fn counts(samples: &[Sample]) -> String {
    let count = |kind: RunKind| samples.iter().filter(|sample| sample.kind == kind).count();
    format!(
        "runs: {} ({} redraws, {} fallback ticks, {} draws alone)",
        samples.len(),
        count(RunKind::Redraw),
        count(RunKind::Tick),
        count(RunKind::Draw),
    )
}

/// Describes the spread of some durations: how many, the 1st and 99th
/// percentiles, the median and the largest.
fn spread(name: &str, mut values: Vec<Duration>) -> String {
    values.sort_unstable();
    let (Some(p1), Some(median), Some(p99), Some(&max)) =
        (percentile(&values, 0.01), percentile(&values, 0.5), percentile(&values, 0.99), values.last())
    else {
        return format!("{name}: none");
    };
    format!(
        "{name}: {} samples, p1 {}, median {}, p99 {}, max {}",
        values.len(),
        millis(p1),
        millis(median),
        millis(p99),
        millis(max),
    )
}

/// Returns the value at `fraction` through `sorted`, by nearest rank, or
/// `None` if it's empty.
pub(crate) fn percentile<T: Copy>(sorted: &[T], fraction: f64) -> Option<T> {
    let rank = ((fraction * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len().max(1));
    sorted.get(rank - 1).copied()
}

/// Says how often the loop waited on steady runs, as hitch compensation's
/// pacing gate sees it.
fn waiting(samples: &[Sample], derived: &[Derived], steady: &[usize]) -> String {
    let (mut waited, mut known) = (0_u32, 0_u32);
    for &index in steady {
        if let (Some(wait), Some(typical)) = (samples[index].wait(), derived[index].typical) {
            known += 1;
            if wait >= typical.mul_f64(WAITING_FACTOR) {
                waited += 1;
            }
        }
    }
    if known == 0 {
        return "waiting: unknown".to_owned();
    }
    format!(
        "waiting: the loop waited at least {:.0}% of the typical interval on {waited} of {known} steady runs ({:.0}%); \
         hitch compensation's pacing gate only arms the floor for a loop that waits",
        WAITING_FACTOR * 100.0,
        f64::from(waited) * 100.0 / f64::from(known),
    )
}

/// Counts the slow intervals, and lists the first few that no disruption
/// caused, each with the intervals that follow it.
fn slow_intervals(samples: &[Sample], derived: &[Derived], in_episode: &[bool]) -> Vec<String> {
    let slow: Vec<usize> = (0..derived.len()).filter(|&index| derived[index].flags.contains(Flags::SLOW)).collect();
    let spontaneous: Vec<usize> = slow.iter().copied().filter(|&index| !in_episode[index]).collect();
    let mut lines = vec![format!(
        "slow intervals (over {SLOW_FACTOR}x typical): {} after disruptions, {} spontaneous",
        slow.len() - spontaneous.len(),
        spontaneous.len(),
    )];
    for &start in spontaneous.iter().take(LISTED) {
        let following: Vec<String> = (start..samples.len())
            .filter(|&index| samples[index].timing.is_some())
            .take(6)
            .map(|index| interval_with_flags(derived[index]))
            .collect();
        lines.push(format!("  spontaneous at {:.2} s: {}", samples[start].entry.as_secs_f64(), following.join(" ")));
    }
    lines
}

/// Counts the bursts, runs of catch-up frames in a row, split by whether a
/// disruption caused them.
fn bursts(derived: &[Derived], in_episode: &[bool]) -> String {
    let (mut injected, mut spontaneous, mut frames, mut current, mut longest) = (0_u32, 0_u32, 0_u32, 0_u32, 0_u32);
    for (index, run) in derived.iter().enumerate() {
        if run.flags.contains(Flags::BURST) {
            if current == 0 {
                if in_episode[index] {
                    injected += 1;
                } else {
                    spontaneous += 1;
                }
            }
            current += 1;
            frames += 1;
            longest = longest.max(current);
        } else if run.interval.is_some() {
            current = 0;
        }
    }
    format!(
        "bursts: {injected} after disruptions, {spontaneous} spontaneous, {frames} frames in all, the longest {longest} frames"
    )
}

/// Counts the long blocks.
fn stalls(derived: &[Derived]) -> String {
    let intervals: Vec<Duration> = derived
        .iter()
        .filter(|run| run.flags.contains(Flags::STALL))
        .map(|run| run.interval.unwrap_or_default())
        .collect();
    format!(
        "long blocks (an interval, acquire or present over max_dt): {}, the longest interval among them {}",
        intervals.len(),
        intervals.iter().max().map_or_else(|| "none".to_owned(), |&longest| millis(longest)),
    )
}

/// Describes one disruption: what it was, when, and the intervals from its
/// first frame on, with their flags' letters.
fn describe(episode: &Episode, samples: &[Sample], derived: &[Derived]) -> String {
    let at = episode.runs.first().map_or(0.0, |&index| samples[index].entry.as_secs_f64());
    let mut line = format!("{} at {at:.2} s:", episode.event.disruption.name());
    for &index in &episode.runs {
        let _ = write!(line, " {}", interval_with_flags(derived[index]));
    }
    line
}

/// Formats a run's interval in milliseconds, followed by its flags' letters.
fn interval_with_flags(derived: Derived) -> String {
    let interval =
        derived.interval.map_or_else(|| "-".to_owned(), |interval| format!("{:.1}", interval.as_secs_f64() * 1000.0));
    format!("{interval}{}", derived.flags.letters())
}

/// Describes game time over wall time, as the diagnostic cart's soak does.
fn game_time(samples: &[Sample]) -> String {
    match game_time_ratios(samples) {
        Some((ratio, unclamped, clamped)) => format!(
            "game time over wall time: {ratio:.4}, or {unclamped:.4} with the {} the max_dt clamp dropped added back",
            millis(clamped),
        ),
        None => "game time over wall time: unknown, fewer than two ticks".to_owned(),
    }
}

/// Returns game time over wall time from the first tick to the last, the
/// same with the time the `max_dt` clamp dropped added back, and that time.
///
/// A tick's time is its acquire where it has one, and the cart's entry for
/// the fallback tick. That's within microseconds of GEEB's tick times on
/// native. On web GEEB's are on the document timeline's scale, which runs a
/// near-constant lag behind (about 12 ms in Firefox), so the ratio over a
/// run is the same to within that lag. The first tick's `dt` covers time
/// before the first tick, so it's left out.
pub(crate) fn game_time_ratios(samples: &[Sample]) -> Option<(f64, f64, Duration)> {
    let mut ticks = samples.iter().filter_map(|sample| {
        let dt = sample.dt?;
        Some((sample.timing.map_or(sample.entry, |timing| timing.acquired), dt))
    });
    let (first, _) = ticks.next()?;
    let (mut last, mut game, mut clamped) = (first, Duration::ZERO, Duration::ZERO);
    for (at, dt) in ticks {
        game += dt;
        clamped += at.saturating_sub(last).saturating_sub(MAX_DT);
        last = at;
    }
    let wall = last.saturating_sub(first).as_secs_f64();
    (wall > 0.0).then(|| (game.as_secs_f64() / wall, (game + clamped).as_secs_f64() / wall, clamped))
}

/// Compares the browser's clocks, on web: intervals measured from the
/// document timeline and from `performance.now()` at `RedrawRequested`, how
/// many of each are short enough to be catch-up frames, and whether the
/// timeline reads the time `requestAnimationFrame` passes its callbacks.
///
/// Returns nothing on native, where there's no timeline.
fn web(samples: &[Sample], derived: &[Derived]) -> Vec<String> {
    if samples.iter().all(|sample| sample.timeline.is_none()) {
        return Vec::new();
    }

    let (mut timeline, mut requested) = (Vec::new(), Vec::new());
    let (mut short_timeline, mut short_requested) = (0_u32, 0_u32);
    let mut previous: Option<&Sample> = None;
    for (sample, derived) in samples.iter().zip(derived) {
        let Some(timing) = sample.timing else {
            previous = None;
            continue;
        };
        if let Some(previous) = previous {
            let short = derived.typical.map(|typical| typical.mul_f64(SHORT_FACTOR));
            if let (Some(before), Some(now)) = (previous.timeline, sample.timeline) {
                let interval = Duration::from_secs_f64((now - before).max(0.0) / 1000.0);
                short_timeline += u32::from(short.is_some_and(|short| interval < short));
                timeline.push(interval);
            }
            if let Some(before) = previous.timing {
                let interval = timing.redraw_requested.saturating_sub(before.redraw_requested);
                short_requested += u32::from(short.is_some_and(|short| interval < short));
                requested.push(interval);
            }
        }
        previous = Some(sample);
    }

    let (mut same, mut different, mut missing) = (0_u32, 0_u32, 0_u32);
    for sample in samples {
        let Some(timeline) = sample.timeline else { continue };
        match sample.raf {
            Some(raf) if (raf - timeline).abs() < 0.01 => same += 1,
            Some(_) => different += 1,
            None => missing += 1,
        }
    }

    vec![
        format!("{}, {short_timeline} under {SHORT_FACTOR}x typical", spread("timeline intervals", timeline)),
        format!(
            "{}, {short_requested} under {SHORT_FACTOR}x typical",
            spread("performance.now() intervals at RedrawRequested", requested)
        ),
        format!(
            "requestAnimationFrame's timestamp against the timeline: {same} the same, {different} different, {missing} missing"
        ),
    ]
}

/// Formats a duration in milliseconds, to the hundredth.
fn millis(duration: Duration) -> String {
    format!("{:.2} ms", duration.as_secs_f64() * 1000.0)
}
