//! When each stage of a redraw happened: [`FrameTiming`], and the
//! [`FrameCheckpoints`] it holds for one frame.
//!
//! The runtime marks each stage as `on_redraw` reaches it, so every reading
//! is taken in one place, on every platform. These are measurements, read
//! with `Instant::now()`. A redraw's tick time is a `Timestamp`, GEEB's
//! internal tick time: on native it's [`FrameCheckpoints::acquired`] itself,
//! and on web it's the document timeline, which counts refreshes. Carts see
//! the readings through
//! [`CartCtx::frame_timing`](crate::CartCtx::frame_timing), with the
//! `diagnostics` feature.
//!
//! The times are [`Instant`]s, so on web they're `performance.now()`, with
//! its coarse resolution (see [`time`](crate::time)).

#![cfg_attr(
    not(feature = "diagnostics"),
    expect(unreachable_pub, reason = "FrameTiming is only re-exported with the diagnostics feature")
)]
#![cfg_attr(
    all(not(feature = "diagnostics"), not(test)),
    expect(dead_code, reason = "the readings are only read by diagnostic carts and the tests")
)]

use crate::time::{Duration, Instant};

/// When each stage of one frame happened: the `RedrawRequested` that started
/// it, the acquire's return, and the present call.
///
/// A stage that hasn't been reached yet holds the time of the stage before
/// it, so the stages never go backwards, and an unreached stage reads as
/// taking no time. While the cart runs, its frame's present hasn't happened
/// yet, so [`present_called`](Self::present_called) and
/// [`present_finished`](Self::present_finished) both hold
/// [`acquired`](Self::acquired), and [`present_took`](Self::present_took) is
/// zero. They're only real on [`FrameTiming::previous`], the last frame that
/// presented.
#[derive(Debug, Clone, Copy)]
pub struct FrameCheckpoints {
    /// When GEEB received `RedrawRequested`.
    redraw_requested: Instant,

    /// When the acquire returned with a surface texture.
    acquired: Instant,

    /// When `present` was called.
    present_called: Instant,

    /// When `present` returned.
    present_finished: Instant,
}

impl FrameCheckpoints {
    /// Starts a frame at its `RedrawRequested`, with every later stage at the
    /// same time until it's marked.
    #[must_use]
    pub(crate) const fn new(redraw_requested: Instant) -> Self {
        // Cascade set to ensure each stage is never earlier
        Self {
            redraw_requested,
            acquired: redraw_requested,
            present_called: redraw_requested,
            present_finished: redraw_requested,
        }
    }
}

impl FrameCheckpoints {
    /// Marks the acquire's return at `at`, and moves the present's stages up
    /// to it.
    const fn mark_acquired_at(&mut self, at: Instant) {
        // Cascade set to ensure each stage is never earlier
        self.acquired = at;
        self.present_called = at;
        self.present_finished = at;
    }

    /// Marks the present call at `at`, and moves its return up to it.
    const fn mark_present_called_at(&mut self, at: Instant) {
        // Cascade set to ensure each stage is never earlier
        self.present_called = at;
        self.present_finished = at;
    }

    /// Marks the present's return at `at`.
    const fn mark_present_finished_at(&mut self, at: Instant) {
        // Cascade set to ensure each stage is never earlier
        self.present_finished = at;
    }
}

impl FrameCheckpoints {
    /// Returns when GEEB received the `RedrawRequested` that started this
    /// frame.
    #[must_use]
    pub const fn redraw_requested(&self) -> Instant {
        self.redraw_requested
    }

    /// Returns when the acquire returned with this frame's surface texture.
    ///
    /// It's the point just after every call that can block, so it's the
    /// reading most tightly locked to whatever paces the loop. On native,
    /// it's also the tick's time, so `dt` and the average frame time are
    /// measured from exactly this reading. On web, they come from the
    /// document timeline instead.
    #[must_use]
    pub const fn acquired(&self) -> Instant {
        self.acquired
    }

    /// Returns when this frame's `present` was called, or
    /// [`acquired`](Self::acquired) if it hasn't been yet.
    ///
    /// It marks where the loop's own work for the frame ends. The next
    /// frame's `acquired` minus this is how long the loop waited, on the
    /// display, the GPU or the event loop, before that frame could start.
    #[must_use]
    pub const fn present_called(&self) -> Instant {
        self.present_called
    }

    /// Returns when this frame's `present` returned, or
    /// [`present_called`](Self::present_called) if it hasn't yet.
    #[must_use]
    pub const fn present_finished(&self) -> Instant {
        self.present_finished
    }

    /// Returns how long this frame's `present` took, or zero if it hasn't
    /// happened yet.
    #[must_use]
    pub fn present_took(&self) -> Duration {
        self.present_finished.duration_since(self.present_called)
    }
}

/// The timing of the frame being drawn and of the last one presented, for
/// timing carts checking GEEB's loop.
///
/// Read it through
/// [`CartCtx::frame_timing`](crate::CartCtx::frame_timing), with the
/// `diagnostics` feature. Game code shouldn't depend on it.
#[derive(Debug, Default, Clone, Copy)]
pub struct FrameTiming {
    /// The frame being drawn, from its `RedrawRequested` until it presents
    /// or is abandoned.
    pub(crate) current: Option<FrameCheckpoints>,

    /// The last frame that presented.
    pub(crate) previous: Option<FrameCheckpoints>,
}

impl FrameTiming {
    /// Starts a new current frame, at `RedrawRequested`, and returns the
    /// time it read. A current frame left over from before is replaced.
    pub(crate) fn mark_redraw(&mut self) -> Instant {
        let now = Instant::now();
        self.mark_time_redraw_at(now);
        now
    }

    /// Marks the acquire's return on the current frame, and returns the time
    /// it read. Without a current frame, it only reads the time.
    pub(crate) fn mark_acquired(&mut self) -> Instant {
        let now = Instant::now();
        let Some(current) = &mut self.current else {
            return now;
        };
        current.mark_acquired_at(now);
        now
    }

    /// Marks the present call on the current frame, and returns the time it
    /// read.
    pub(crate) fn mark_present_called(&mut self) -> Instant {
        let now = Instant::now();
        let Some(current) = &mut self.current else {
            return now;
        };
        current.mark_present_called_at(now);
        now
    }

    /// Marks the present's return on the current frame, which then becomes
    /// [`previous`](Self::previous), and returns the time it read.
    pub(crate) fn mark_present_finished(&mut self) -> Instant {
        let now = Instant::now();
        let Some(current) = &mut self.current else {
            return now;
        };
        current.mark_present_finished_at(now);
        self.previous = self.current.take();
        now
    }

    /// Drops the current frame without presenting it, after a skipped or
    /// lost acquire, or any other redraw that didn't present.
    ///
    /// [`previous`](Self::previous) is kept, so it always describes a frame
    /// that really presented.
    pub(crate) const fn mark_present_abandoned(&mut self) {
        self.current = None;
    }
}

impl FrameTiming {
    /// Returns the frame being drawn, during a redraw that acquired a
    /// surface texture: in its `tick` and its `draw`. Its present hasn't
    /// happened yet (see [`FrameCheckpoints`]).
    ///
    /// Returns `None` in init and on the fallback tick, which don't acquire.
    #[must_use]
    pub const fn current(&self) -> Option<&FrameCheckpoints> {
        self.current.as_ref()
    }

    /// Returns the last frame that presented, or `None` before the first
    /// present.
    ///
    /// Redraws that didn't present, after a skipped or lost acquire, never
    /// replace it. During a redraw, the current frame's
    /// [`acquired`](FrameCheckpoints::acquired) minus this frame's
    /// [`present_called`](FrameCheckpoints::present_called) is how long the
    /// loop waited before the current frame.
    #[must_use]
    pub const fn previous(&self) -> Option<&FrameCheckpoints> {
        self.previous.as_ref()
    }
}

impl FrameTiming {
    /// Starts a new current frame whose `RedrawRequested` came at
    /// `redraw_requested`.
    const fn mark_time_redraw_at(&mut self, redraw_requested: Instant) {
        self.current = Some(FrameCheckpoints::new(redraw_requested));
    }
}

#[cfg(test)]
mod tests {
    //! Tests for [`FrameCheckpoints`] and [`FrameTiming`].
    //!
    //! The checkpoints' stages are set through the `_at` methods, so their times
    //! are exact offsets from `start`. `FrameTiming`'s own marks read the clock,
    //! so the tests of what it holds after a present, an abandoned redraw or
    //! between redraws compare the instants each mark returns with the ones it
    //! stored, and check only the order of the rest.

    use super::*;

    /// Returns `n` milliseconds.
    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Returns a frame's four stages, in order.
    const fn stages(frame: &FrameCheckpoints) -> [Instant; 4] {
        [frame.redraw_requested(), frame.acquired(), frame.present_called(), frame.present_finished()]
    }

    /// Runs one whole redraw through `timing`'s own marks, as `on_redraw` does
    /// when it presents, and returns the instant each mark returned.
    fn present(timing: &mut FrameTiming) -> [Instant; 4] {
        [timing.mark_redraw(), timing.mark_acquired(), timing.mark_present_called(), timing.mark_present_finished()]
    }

    /// Nothing has been drawn or presented before the first redraw, which is
    /// what init sees.
    #[test]
    fn starts_with_no_frames() {
        let timing = FrameTiming::default();
        assert!(timing.current().is_none());
        assert!(timing.previous().is_none());
    }

    /// A new frame has every stage at its `RedrawRequested`, so an unreached
    /// stage takes no time.
    #[test]
    fn new_frame_holds_its_redraw_time_in_every_stage() {
        let start = Instant::now();
        let frame = FrameCheckpoints::new(start);
        assert_eq!(stages(&frame), [start; 4]);
        assert_eq!(frame.present_took(), Duration::ZERO);
    }

    /// Each mark sets its own stage and moves every later one up to it, so
    /// while the cart runs, the present's stages hold the acquire and the
    /// present takes no time.
    #[test]
    fn marks_move_the_later_stages_up() {
        let start = Instant::now();
        let mut frame = FrameCheckpoints::new(start);

        frame.mark_acquired_at(start + ms(2));
        assert_eq!(stages(&frame), [start, start + ms(2), start + ms(2), start + ms(2)]);
        assert_eq!(frame.present_took(), Duration::ZERO);

        frame.mark_present_called_at(start + ms(9));
        assert_eq!(stages(&frame), [start, start + ms(2), start + ms(9), start + ms(9)]);

        frame.mark_present_finished_at(start + ms(10));
        assert_eq!(stages(&frame), [start, start + ms(2), start + ms(9), start + ms(10)]);
    }

    /// The present's duration runs from its call to its return, not from the
    /// acquire.
    #[test]
    fn present_took_runs_from_call_to_return() {
        let start = Instant::now();
        let mut frame = FrameCheckpoints::new(start);
        frame.mark_acquired_at(start + ms(1));
        frame.mark_present_called_at(start + ms(12));
        frame.mark_present_finished_at(start + ms(15));
        assert_eq!(frame.present_took(), ms(3));
    }

    /// A new redraw replaces a current frame left over from one that never
    /// finished, and leaves the previous frame alone.
    #[test]
    fn redraw_replaces_a_leftover_current_frame() {
        let start = Instant::now();
        let mut timing = FrameTiming::default();
        timing.mark_time_redraw_at(start);
        timing.mark_time_redraw_at(start + ms(16));
        assert_eq!(timing.current().map(FrameCheckpoints::redraw_requested), Some(start + ms(16)));
        assert!(timing.previous().is_none());
    }

    /// A redraw that presents becomes the previous frame, with the instants
    /// its marks returned, including the acquire `dt` is measured from. It
    /// leaves no current frame behind, which is what the fallback tick sees.
    #[test]
    fn presented_frame_becomes_previous() {
        let mut timing = FrameTiming::default();
        let marked = present(&mut timing);

        assert!(timing.current().is_none());
        let previous = timing.previous().expect("the frame presented");
        assert_eq!(stages(previous), marked);
        assert!(marked.is_sorted());
    }

    /// During a redraw, the current frame is the one being drawn, and the
    /// previous frame is still the last one presented.
    #[test]
    fn redraw_in_progress_keeps_the_last_present() {
        let mut timing = FrameTiming::default();
        let first = present(&mut timing);
        let redraw = timing.mark_redraw();
        let acquired = timing.mark_acquired();

        let current = timing.current().expect("a redraw is in progress");
        assert_eq!(stages(current), [redraw, acquired, acquired, acquired]);
        assert_eq!(timing.previous().map(stages), Some(first));
    }

    /// A redraw that doesn't present leaves no current frame, and doesn't
    /// replace the last frame that presented, so the next frame's wait is
    /// measured from a present that really happened.
    #[test]
    fn abandoned_redraw_keeps_the_last_present() {
        let mut timing = FrameTiming::default();
        let first = present(&mut timing);
        timing.mark_redraw();
        timing.mark_acquired();
        timing.mark_present_abandoned();

        assert!(timing.current().is_none());
        assert_eq!(timing.previous().map(stages), Some(first));
    }

    /// Marks without a current frame only read the clock: they don't start a
    /// frame, and the present's return doesn't clear the previous one.
    #[test]
    fn marks_without_a_current_frame_change_nothing() {
        let mut timing = FrameTiming::default();
        let first = present(&mut timing);
        timing.mark_acquired();
        timing.mark_present_called();
        timing.mark_present_finished();

        assert!(timing.current().is_none());
        assert_eq!(timing.previous().map(stages), Some(first));
    }
}
