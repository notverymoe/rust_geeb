//! Disruptions: frames slowed on purpose, so the samples show what follows a
//! slow frame on each platform, and their schedule.
//!
//! A disrupted frame busy-waits until its work, counted from the acquire,
//! has taken as long as the disruption asks. Sizes are in typical intervals,
//! so the same pattern means the same thing at 60 Hz and at 240 Hz.

use geeb::time::{Duration, Instant};

/// One way of slowing frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Disruption {
    /// One frame whose work takes this many typical intervals. Above 1.5,
    /// its interval is slow to hitch compensation. Below, a queued frame or
    /// adaptive sync may absorb it, but at a fixed refresh rate with nothing
    /// queued, any frame over one interval misses a refresh.
    Slow(f64),

    /// Several frames in a row, each taking `periods` typical intervals.
    /// Below 1.5, no single interval is slow where a queued frame or adaptive
    /// sync absorbs it, but the loop falls behind all the same. At a fixed
    /// refresh rate with nothing queued, each frame misses a refresh instead.
    Spread {
        /// How many frames in a row.
        frames: u32,

        /// How long each frame's work takes, in typical intervals.
        periods: f64,
    },

    /// One frame whose work takes this long, whatever the interval. Past
    /// `max_dt`, it's a long block.
    Block(Duration),
}

impl Disruption {
    /// Returns how many frames in a row it slows.
    pub(crate) const fn frames(self) -> u32 {
        match self {
            Self::Spread { frames, .. } => frames,
            Self::Slow(_) | Self::Block(_) => 1,
        }
    }

    /// Returns how long one of its frames' work takes, from the acquire to
    /// the end of `draw`, or `None` while the typical interval isn't known.
    pub(crate) fn work(self, typical: Option<Duration>) -> Option<Duration> {
        match self {
            Self::Slow(periods) | Self::Spread { periods, .. } => typical.map(|typical| typical.mul_f64(periods)),
            Self::Block(time) => Some(time),
        }
    }

    /// Names it for the samples file and the summary: `slow:1.60`,
    /// `spread:1.25x3` or `block:70ms`.
    pub(crate) fn name(self) -> String {
        match self {
            Self::Slow(periods) => format!("slow:{periods:.2}"),
            Self::Spread { frames, periods } => format!("spread:{periods:.2}x{frames}"),
            Self::Block(time) => format!("block:{}ms", time.as_millis()),
        }
    }
}

/// One frame's part in a disruption.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Event {
    /// The disruption.
    pub(crate) disruption: Disruption,

    /// Which of its frames this is, from 0.
    pub(crate) frame: u32,
}

impl Event {
    /// Labels the frame for the samples file: the disruption's name, and for
    /// one of several frames, which one (`spread:1.25x3:2/3`).
    pub(crate) fn label(self) -> String {
        let frames = self.disruption.frames();
        if frames > 1 {
            format!("{}:{}/{frames}", self.disruption.name(), self.frame + 1)
        } else {
            self.disruption.name()
        }
    }
}

/// When the next disruption starts, and the one in progress.
pub(crate) struct Schedule {
    /// The disruptions, used in turn.
    pattern: &'static [Disruption],

    /// The time between the starts of two disruptions.
    every: Duration,

    /// When the next disruption is due, as a time since init.
    next_at: Duration,

    /// How many disruptions have started.
    started: usize,

    /// The next frame of the disruption in progress, if any.
    active: Option<Event>,
}

impl Schedule {
    /// Creates a schedule whose first disruption is due `first_at` after
    /// init.
    pub(crate) const fn new(pattern: &'static [Disruption], first_at: Duration, every: Duration) -> Self {
        Self { pattern, every, next_at: first_at, started: 0, active: None }
    }

    /// Returns the disruption frame for a drawing run that started at `now`,
    /// a time since init, if one is due or in progress.
    ///
    /// A disruption starts on the first drawing run once it's due, and each
    /// of its frames lands on one drawing run, in a row. The next is due
    /// `every` after this one starts.
    pub(crate) fn next(&mut self, now: Duration) -> Option<Event> {
        if self.active.is_none() && now >= self.next_at && !self.pattern.is_empty() {
            let disruption = self.pattern[self.started % self.pattern.len()];
            self.started += 1;
            self.next_at = now + self.every;
            self.active = Some(Event { disruption, frame: 0 });
        }

        let event = self.active?;
        let next = Event { frame: event.frame + 1, ..event };
        self.active = (next.frame < event.disruption.frames()).then_some(next);
        Some(event)
    }
}

/// Busy-waits until `deadline`.
///
/// It spins rather than sleeping, because the main thread can't sleep on the
/// web, and a sleep's wake-up is too coarse to size a frame's work.
pub(crate) fn spin_until(deadline: Instant) {
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATTERN: &[Disruption] = &[Disruption::Slow(2.0), Disruption::Spread { frames: 2, periods: 1.35 }];

    /// Nothing is due before the first time, then the pattern runs in turn,
    /// each spread frame on its own run, and wraps around.
    #[test]
    fn schedule_runs_the_pattern_in_turn() {
        let second = Duration::from_secs(1);
        let mut schedule = Schedule::new(PATTERN, second, second);
        let labels = [0, 1000, 1010, 2000, 2010, 2020, 3000]
            .map(|ms| schedule.next(Duration::from_millis(ms)).map(Event::label));
        assert_eq!(
            labels,
            [
                None,
                Some("slow:2.00".to_owned()),
                None,
                Some("spread:1.35x2:1/2".to_owned()),
                Some("spread:1.35x2:2/2".to_owned()),
                None,
                Some("slow:2.00".to_owned()),
            ]
        );
    }

    /// Sized disruptions scale with the typical interval, and wait for one.
    #[test]
    fn work_scales_with_the_typical_interval() {
        let typical = Duration::from_millis(10);
        assert_eq!(Disruption::Slow(2.0).work(Some(typical)), Some(Duration::from_millis(20)));
        assert_eq!(Disruption::Slow(2.0).work(None), None);
        assert_eq!(Disruption::Block(Duration::from_millis(70)).work(None), Some(Duration::from_millis(70)));
    }
}
