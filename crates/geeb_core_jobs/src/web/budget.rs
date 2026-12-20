//! How long the web runner's drains may run. While the page is visible, jobs
//! get the browser's idle time, and at least a minimum each frame even when
//! there's none, so a cart that fills its frames still loads. While it's
//! hidden, when frames stop or slow to about one a second, each drain gets a
//! fixed slice.

use std::time::Duration;

/// How much of the browser's idle time a drain leaves unused, so the poll
/// that crosses the deadline doesn't run into the next frame.
const IDLE_MARGIN: Duration = Duration::from_millis(1);

/// What to do once a drain ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NextDrain {
    /// Nothing: the queue is empty.
    None,

    /// Post another drain at once: the page is hidden, and frames may never
    /// come to restart it.
    Post,

    /// Ask for the browser's next idle period. The next frame also drains up
    /// to its minimum.
    Idle,
}

/// The web runner's drain budget.
#[derive(Debug)]
pub(crate) struct DrainBudget {
    /// The least time drains get in total each frame while the page is
    /// visible, idle time or not.
    minimum: Duration,

    /// How long one drain may run while the page is hidden.
    hidden_slice: Duration,

    /// How long visible drains have run since the last frame started.
    spent: Duration,
}

impl DrainBudget {
    /// Returns a budget with nothing spent.
    pub(crate) const fn new(minimum: Duration, hidden_slice: Duration) -> Self {
        Self { minimum, hidden_slice, spent: Duration::ZERO }
    }

    /// Sets the least time drains get each frame, from the current frame on:
    /// what's already spent this frame still counts.
    pub(crate) const fn set_minimum(&mut self, minimum: Duration) {
        self.minimum = minimum;
    }

    /// Starts a frame, with its minimum unspent.
    pub(crate) const fn frame_started(&mut self) {
        self.spent = Duration::ZERO;
    }

    /// Returns how long a drain starting now may run. `idle` is the idle time
    /// the browser reported left, for a drain run from an idle callback.
    pub(crate) fn allowance(&self, hidden: bool, idle: Option<Duration>) -> Duration {
        if hidden {
            return self.hidden_slice;
        }
        let minimum_left = self.minimum.saturating_sub(self.spent);
        idle.map_or(minimum_left, |idle| idle.saturating_sub(IDLE_MARGIN).max(minimum_left))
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

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Returns a budget with a 2 ms minimum and a 10 ms hidden slice.
    fn budget() -> DrainBudget {
        DrainBudget::new(2 * MS, 10 * MS)
    }

    #[test]
    fn woken_drains_share_the_frames_minimum() {
        let mut budget = budget();
        assert_eq!(budget.allowance(false, None), 2 * MS);
        budget.drain_ended(MS + MS / 2, false, false);
        assert_eq!(budget.allowance(false, None), MS / 2);
        budget.drain_ended(MS, false, false);
        assert_eq!(budget.allowance(false, None), Duration::ZERO);
    }

    #[test]
    fn idle_drains_get_the_idle_time_less_the_margin() {
        let budget = budget();
        assert_eq!(budget.allowance(false, Some(9 * MS)), 8 * MS);
    }

    #[test]
    fn idle_drains_get_at_least_the_minimum_left() {
        let mut budget = budget();
        assert_eq!(budget.allowance(false, Some(MS / 2)), 2 * MS);
        budget.drain_ended(2 * MS, false, true);
        assert_eq!(budget.allowance(false, Some(MS / 2)), Duration::ZERO);
    }

    #[test]
    fn a_frame_refills_the_minimum() {
        let mut budget = budget();
        budget.drain_ended(5 * MS, false, true);
        budget.frame_started();
        assert_eq!(budget.allowance(false, None), 2 * MS);
    }

    #[test]
    fn a_new_minimum_applies_mid_frame_with_what_was_spent() {
        let mut budget = budget();
        budget.drain_ended(MS, false, false);
        budget.set_minimum(12 * MS);
        assert_eq!(budget.allowance(false, None), 11 * MS);
        budget.set_minimum(MS / 2);
        assert_eq!(budget.allowance(false, None), Duration::ZERO);
    }

    #[test]
    fn hidden_drains_get_a_fixed_slice_and_leave_the_minimum_alone() {
        let mut budget = budget();
        assert_eq!(budget.allowance(true, Some(30 * MS)), 10 * MS);
        budget.drain_ended(10 * MS, true, false);
        assert_eq!(budget.allowance(false, None), 2 * MS);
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
