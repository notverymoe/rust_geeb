//! How long the web runner's drains may run. While the page is visible, jobs
//! get the first three quarters of each frame, less what the cart takes, then
//! the browser's idle time, and always at least a minimum, so a cart that
//! fills its frames still loads. While it's hidden, when frames stop or slow
//! to about one a second, each drain gets a fixed slice.
//!
//! Idle time alone isn't enough: Firefox gives none unless it expects 3 ms or
//! more before the next frame, so at high refresh rates it gives next to
//! nothing, and its guess at the rate can be wrong at low ones.

use std::time::Duration;

use web_time::Instant;

/// How much of the browser's idle time a drain leaves unused, so the poll
/// that crosses the deadline doesn't run into the next frame.
const IDLE_MARGIN: Duration = Duration::from_millis(1);

/// How many of the latest frames say how long a frame is.
const FRAMES_KEPT: usize = 120;

/// How many frames have to have passed before they say anything.
const FRAMES_NEEDED: usize = 10;

/// What to do once a drain ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextDrain {
    /// Nothing: the queue is empty.
    None,

    /// Post another drain at once: the page is hidden, and frames may never
    /// come to restart it.
    Post,

    /// Ask for the browser's next idle period. The next frame also drains, up
    /// to its share or its minimum.
    Idle,
}

/// The web runner's drain budget.
#[derive(Debug)]
pub(crate) struct DrainBudget {
    /// The least time drains get in total each frame while the page is
    /// visible, whatever else the frame holds.
    minimum: Duration,

    /// How long one drain may run while the page is hidden.
    hidden_slice: Duration,

    /// How long visible drains have run since the last frame started.
    spent: Duration,

    /// When the last frame started, if one has.
    frame_started_at: Option<Instant>,

    /// When the jobs' share of the frame ends, once its length is known.
    share_ends_at: Option<Instant>,

    /// The times between the latest frames.
    intervals: Intervals,
}

impl DrainBudget {
    /// Returns a budget with nothing spent.
    pub(crate) const fn new(minimum: Duration, hidden_slice: Duration) -> Self {
        Self {
            minimum,
            hidden_slice,
            spent: Duration::ZERO,
            frame_started_at: None,
            share_ends_at: None,
            intervals: Intervals::new(),
        }
    }

    /// Sets the least time drains get each frame, from the current frame on:
    /// what's already spent this frame still counts.
    pub(crate) const fn set_minimum(&mut self, minimum: Duration) {
        self.minimum = minimum;
    }

    /// Starts a frame, with its minimum unspent, before the cart does
    /// anything in it: the cart's own time comes out of the jobs' share.
    pub(crate) fn frame_started(&mut self, now: Instant) {
        self.spent = Duration::ZERO;
        if let Some(last) = self.frame_started_at.replace(now) {
            self.intervals.add(now.saturating_duration_since(last));
        }
        self.share_ends_at = self.intervals.frame_length().map(|length| now + length * 3 / 4);
    }

    /// Returns how long a drain starting now may run. `idle` is the idle time
    /// the browser reported left, for a drain run from an idle callback.
    pub(crate) fn allowance(&self, now: Instant, hidden: bool, idle: Option<Duration>) -> Duration {
        if hidden {
            return self.hidden_slice;
        }
        let minimum_left = self.minimum.saturating_sub(self.spent);
        let share_left = self.share_ends_at.map_or(Duration::ZERO, |end| end.saturating_duration_since(now));
        let idle_left = idle.map_or(Duration::ZERO, |idle| idle.saturating_sub(IDLE_MARGIN));
        minimum_left.max(share_left).max(idle_left)
    }

    /// Records a drain that ran for `ran`, and returns what follows it.
    /// Hidden drains don't spend the frame's minimum.
    pub(crate) const fn drain_ended(&mut self, ran: Duration, hidden: bool, work_left: bool) -> NextDrain {
        if !hidden {
            self.spent = self.spent.saturating_add(ran);
        }
        match (work_left, hidden) {
            (false, _) => NextDrain::None,
            (true, true) => NextDrain::Post,
            (true, false) => NextDrain::Idle,
        }
    }
}

/// The times between the latest frames, which say how long one is.
#[derive(Debug)]
struct Intervals {
    /// The times, the newest over the oldest once it's full.
    recent: [Duration; FRAMES_KEPT],

    /// How many have been added.
    added: usize,
}

impl Intervals {
    const fn new() -> Self {
        Self { recent: [Duration::ZERO; FRAMES_KEPT], added: 0 }
    }

    const fn add(&mut self, interval: Duration) {
        self.recent[self.added % FRAMES_KEPT] = interval;
        self.added += 1;
    }

    /// Returns how long a frame is, or `None` until there are enough to tell.
    ///
    /// It's the fastest tenth's longest, not the usual one, since jobs can
    /// make frames longer themselves. Going by those would give the jobs more
    /// time in the next, and slow the game down for as long as they last.
    fn frame_length(&self) -> Option<Duration> {
        if self.added < FRAMES_NEEDED {
            return None;
        }
        let mut recent = self.recent;
        let recent = &mut recent[..self.added.min(FRAMES_KEPT)];
        let index = recent.len() / 10;
        Some(*recent.select_nth_unstable(index).1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Returns a budget with a 2 ms minimum and a 10 ms hidden slice.
    fn budget() -> DrainBudget {
        DrainBudget::new(2 * MS, 10 * MS)
    }

    /// Starts `count` frames this far apart, the first of them that long after
    /// `now`, and returns when the last one started.
    fn run_frames(budget: &mut DrainBudget, mut now: Instant, count: usize, interval: Duration) -> Instant {
        for _ in 0..count {
            now += interval;
            budget.frame_started(now);
        }
        now
    }

    #[test]
    fn woken_drains_share_the_frames_minimum() {
        let (mut budget, now) = (budget(), Instant::now());
        assert_eq!(budget.allowance(now, false, None), 2 * MS);
        budget.drain_ended(MS + MS / 2, false, false);
        assert_eq!(budget.allowance(now, false, None), MS / 2);
        budget.drain_ended(MS, false, false);
        assert_eq!(budget.allowance(now, false, None), Duration::ZERO);
    }

    #[test]
    fn idle_drains_get_the_idle_time_less_the_margin() {
        assert_eq!(budget().allowance(Instant::now(), false, Some(9 * MS)), 8 * MS);
    }

    #[test]
    fn idle_drains_get_at_least_the_minimum_left() {
        let (mut budget, now) = (budget(), Instant::now());
        assert_eq!(budget.allowance(now, false, Some(MS / 2)), 2 * MS);
        budget.drain_ended(2 * MS, false, true);
        assert_eq!(budget.allowance(now, false, Some(MS / 2)), Duration::ZERO);
    }

    #[test]
    fn a_frame_refills_the_minimum() {
        let (mut budget, now) = (budget(), Instant::now());
        budget.drain_ended(5 * MS, false, true);
        budget.frame_started(now);
        assert_eq!(budget.allowance(now, false, None), 2 * MS);
    }

    #[test]
    fn a_new_minimum_applies_mid_frame_with_what_was_spent() {
        let (mut budget, now) = (budget(), Instant::now());
        budget.drain_ended(MS, false, false);
        budget.set_minimum(12 * MS);
        assert_eq!(budget.allowance(now, false, None), 11 * MS);
        budget.set_minimum(MS / 2);
        assert_eq!(budget.allowance(now, false, None), Duration::ZERO);
    }

    #[test]
    fn jobs_get_three_quarters_of_a_frame_less_what_the_cart_took() {
        let mut budget = budget();
        let start = run_frames(&mut budget, Instant::now(), 20, 16 * MS);
        assert_eq!(budget.allowance(start, false, None), 12 * MS);
        // The cart took 5 ms before the drain.
        assert_eq!(budget.allowance(start + 5 * MS, false, None), 7 * MS);
        budget.drain_ended(7 * MS, false, true);
        assert_eq!(budget.allowance(start + 12 * MS, false, None), Duration::ZERO);
        // Idle time still comes on top.
        assert_eq!(budget.allowance(start + 12 * MS, false, Some(4 * MS)), 3 * MS);
    }

    #[test]
    fn a_cart_that_fills_its_frames_leaves_the_minimum() {
        let mut budget = budget();
        let start = run_frames(&mut budget, Instant::now(), 20, 16 * MS);
        assert_eq!(budget.allowance(start + 15 * MS, false, None), 2 * MS);
    }

    #[test]
    fn the_first_frames_only_get_the_minimum() {
        let mut budget = budget();
        // Two frames have one interval between them.
        let start = run_frames(&mut budget, Instant::now(), FRAMES_NEEDED, 16 * MS);
        assert_eq!(budget.allowance(start, false, None), 2 * MS);
        let start = run_frames(&mut budget, start, 1, 16 * MS);
        assert_eq!(budget.allowance(start, false, None), 12 * MS);
    }

    #[test]
    fn frames_made_longer_do_not_give_jobs_more() {
        let mut budget = budget();
        let start = run_frames(&mut budget, Instant::now(), FRAMES_KEPT, 16 * MS);
        let start = run_frames(&mut budget, start, FRAMES_KEPT / 2, 40 * MS);
        assert_eq!(budget.allowance(start, false, None), 12 * MS);
        // A display that has really slowed down is followed in the end.
        let start = run_frames(&mut budget, start, FRAMES_KEPT, 40 * MS);
        assert_eq!(budget.allowance(start, false, None), 30 * MS);
    }

    #[test]
    fn hidden_drains_get_a_fixed_slice_and_leave_the_minimum_alone() {
        let (mut budget, now) = (budget(), Instant::now());
        assert_eq!(budget.allowance(now, true, Some(30 * MS)), 10 * MS);
        budget.drain_ended(10 * MS, true, false);
        assert_eq!(budget.allowance(now, false, None), 2 * MS);
    }

    #[test]
    fn work_left_posts_while_hidden_and_asks_for_idle_time_while_visible() {
        let mut budget = budget();
        assert_eq!(budget.drain_ended(MS, false, false), NextDrain::None);
        assert_eq!(budget.drain_ended(MS, true, false), NextDrain::None);
        assert_eq!(budget.drain_ended(MS, true, true), NextDrain::Post);
        assert_eq!(budget.drain_ended(MS, false, true), NextDrain::Idle);
    }
}
