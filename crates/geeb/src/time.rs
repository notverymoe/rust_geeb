// The public docs for this module are on its declaration in `lib.rs`.
//
// `Instant` and `Duration` come from `_impl`, which is `std::time` on native
// and web-time on web. `Timestamp` is GEEB's internal tick time, defined once
// here so `TickClock` sees one type on both platforms; only its constructors
// and its conversion back to an `Instant` differ, inside `_impl`.

pub use _impl::{Duration, Instant};

/// A run's time, as the tick clock uses it: when a redraw's frame or a
/// fallback tick happened.
///
/// It's separate from [`Instant`] so that a plain `Instant::now()` can't
/// reach the tick clock by mistake: each constructor is named for the time it
/// stands for, [`for_redraw`](Self::for_redraw) or
/// [`now_fallback`](Self::now_fallback). On native a redraw's time is the
/// acquire's own reading, and a fallback tick's is `Instant::now()`. On web a
/// redraw's time is the document timeline, which counts the display's
/// refreshes, so `dt` shows no catch-up bursts. Measurements, such as
/// [`FrameTiming`]'s, stay `Instant`s: the timeline doesn't move during a
/// frame.
///
/// On web, all `Timestamp`s are on the timeline's scale, which can run
/// behind `performance.now()` (about 12 ms in Firefox, about 0.3 ms in
/// Chrome). Each redraw's reading records that lag, and
/// [`now_fallback`](Self::now_fallback) subtracts it, so a fallback tick's
/// time is the last frame's time plus the real time since its callback.
/// Tick times, the fallback deadline and the tick clock's clamp then never
/// mix the two scales. [`to_instant`](Self::to_instant) adds the lag back, so
/// winit's `WaitUntil` waits until the real time.
///
/// [`FrameTiming`]: crate::runtime::frame_timing::FrameTiming
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Timestamp(Instant);

impl Timestamp {
    /// Returns the time of the frame being drawn, for a redraw's tick, given
    /// `acquired_at`, when the redraw's acquire returned.
    ///
    /// On native it's `acquired_at` itself, so `dt` and the frame's
    /// diagnostics share one reading. On web it's the document timeline,
    /// and `acquired_at` isn't used: the timeline is the start of the current
    /// frame, fixed for the whole frame, and stale outside one, so only a
    /// redraw should call this. It also records how far the timeline runs
    /// behind `performance.now()`, for [`now_fallback`](Self::now_fallback).
    /// Without a timeline it falls back to `now_fallback`.
    #[cfg_attr(
        not(all(target_family = "wasm", target_os = "unknown")),
        allow(clippy::missing_const_for_fn, reason = "the web version reads the timeline, which can't be const")
    )]
    pub(crate) fn for_redraw(acquired_at: Instant) -> Timestamp {
        Timestamp(_impl::for_redraw(acquired_at))
    }

    /// Returns the current time, for the fallback tick, resets and deadline
    /// checks: anything outside a frame.
    ///
    /// On web it's `performance.now()` minus the lag the last redraw's
    /// reading recorded, which puts it on the timeline's scale. Before the
    /// first frame the lag is zero.
    pub(crate) fn now_fallback() -> Timestamp {
        Timestamp(_impl::now_fallback())
    }

    /// Returns the later of the two times.
    pub(crate) fn max(self, rhs: Timestamp) -> Self {
        Self(self.0.max(rhs.0))
    }

    /// Returns the time `rhs` after this one.
    pub(crate) fn after(self, rhs: Duration) -> Self {
        Self(self.0 + rhs)
    }

    /// Returns how long after `rhs` this time is, or zero if it's earlier.
    pub(crate) fn since(self, rhs: Timestamp) -> Duration {
        self.0.saturating_duration_since(rhs.0)
    }

    /// Returns the real time this stands for, as an `Instant`, for APIs that
    /// take one, such as winit's `WaitUntil`.
    ///
    /// On web it adds back the timeline's lag (see [`Timestamp`]). On native
    /// it's the time as it is.
    #[cfg_attr(
        not(all(target_family = "wasm", target_os = "unknown")),
        allow(clippy::missing_const_for_fn, reason = "the web version reads the timeline's lag, which can't be const")
    )]
    pub(crate) fn to_instant(self) -> Instant {
        _impl::to_instant(self.0)
    }
}

/// Native time: `std::time`, with nothing to convert.
///
/// A redraw's time is the acquire's own `Instant::now()` reading: the acquire
/// blocks or the event loop waits on whatever paces the loop, so the time
/// just after it is already locked to the display.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod _impl {
    pub use std::time::{Duration, Instant};

    /// Returns `acquired_at` unchanged: the acquire's reading is the frame's
    /// time.
    pub(super) const fn for_redraw(acquired_at: Instant) -> Instant {
        acquired_at
    }

    /// Returns the current time.
    pub(super) fn now_fallback() -> Instant {
        Instant::now()
    }

    /// Returns `at` unchanged: a native `Timestamp` is already real time.
    pub(super) const fn to_instant(at: Instant) -> Instant {
        at
    }
}

/// Web time: `web_time`, plus the two browser clocks `Timestamp` reads.
///
/// `performance.now()` and `document.timeline.currentTime` are both
/// milliseconds since the page's time origin. They're converted to
/// `Instant`s through one origin, so they land on the same scale, and the
/// timeline's lag behind `performance.now()` is tracked so fallback times
/// can be put on the timeline's scale.
///
/// GEEB only runs on a page's main thread, which has both clocks. A worker's
/// `performance.now()` counts from the worker's own origin, so none of this
/// would be right there.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
mod _impl {
    use std::{cell::Cell, sync::LazyLock};
    pub use web_time::{Duration, Instant};

    thread_local! {
        /// How far the document timeline ran behind `performance.now()` at
        /// the last redraw's reading: the time between the frame's start and
        /// its callback, plus any offset between the two clocks.
        ///
        /// Only `for_redraw` writes it, so a reading outside a frame, such as
        /// a deadline check, can't move a redraw's time.
        static LAG: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    /// Returns the document timeline's time, the start of the current frame,
    /// and records how far it runs behind `performance.now()`. The acquire's
    /// reading isn't used: it's on `performance.now()`'s scale, and has
    /// catch-up bursts the timeline doesn't.
    ///
    /// The timeline is fixed for the whole frame, and stale outside one.
    /// Without a timeline (the document isn't fully active), it returns
    /// [`now_fallback`] and leaves the lag as it was.
    pub(super) fn for_redraw(_acquired_at: Instant) -> Instant {
        if let Some(timeline) = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.timeline().current_time())
            .map(ms_to_duration)
        {
            LAG.set(performance_now().saturating_sub(timeline));
            from_origin(timeline)
        } else {
            now_fallback()
        }
    }

    /// Returns `performance.now()` on the timeline's scale: minus the lag the
    /// last redraw's reading recorded.
    ///
    /// That's the last frame's timeline time plus the real time since its
    /// callback, so it can be compared with redraw times directly. Before
    /// the first frame the lag is zero, and it's `performance.now()` as is.
    pub(super) fn now_fallback() -> Instant {
        from_origin(performance_now().saturating_sub(LAG.get()))
    }

    /// Converts a time on the timeline's scale back to real time, by adding
    /// the latest lag.
    ///
    /// The lag used is the latest, so a deadline converted soon after it was
    /// computed, as `about_to_wait` does, comes back to the real time it was
    /// set from.
    pub(super) fn to_instant(at: Instant) -> Instant {
        at + LAG.get()
    }

    /// Returns `performance.now()`, the time since the page's time origin.
    fn performance_now() -> Duration {
        web_sys::window()
            .and_then(|window| window.performance())
            .map(|performance| ms_to_duration(performance.now()))
            .expect("GEEB runs on a page's main thread, which has `performance`")
    }

    /// Returns the `Instant` `since_origin` after the page's time origin.
    fn from_origin(since_origin: Duration) -> Instant {
        *ORIGIN + since_origin
    }

    /// The `Instant` at the page's time origin, where `performance.now()` and
    /// the timeline both read zero.
    ///
    /// web-time's `Instant` has no constructor from milliseconds, so the
    /// origin is `Instant::now()` minus `performance.now()`. `performance.now()`
    /// is read first: `Instant::now()` reads the same clock with the same
    /// rounding, so read second it's never earlier, and the subtraction can't
    /// underflow. The origin can be late by the time between the two reads,
    /// rounded to the browser's clock step. That error is the same for every
    /// time converted through it, so it cancels between them, and against a
    /// plain `Instant::now()` it's at most a step (1 ms in Firefox).
    static ORIGIN: LazyLock<Instant> = LazyLock::new(|| {
        let since_origin = performance_now();
        Instant::now()
            .checked_sub(since_origin)
            .expect("`Instant::now` reads the same clock after `performance.now`, with the same rounding")
    });

    /// Converts milliseconds, as the browser's clocks report them, into a
    /// `Duration`.
    ///
    /// It rounds as web-time does (whole milliseconds, plus the fraction
    /// rounded to nanoseconds), so a reading converted here matches the
    /// `Instant` web-time would build from it. [`ORIGIN`] relies on that.
    fn ms_to_duration(ms: f64) -> Duration {
        // The casts saturate, so a negative or NaN time becomes zero.
        Duration::from_millis(ms.trunc() as u64) + Duration::from_nanos((ms.fract() * 1.0e6).round() as u64)
    }
}
