//! Makes loads wait for each other, so that they don't all hold memory at once.
//!
//! - **Decodes take turns.** A load holds its texture, and often the whole image as well, from the start of its decode
//!   to the end. Jobs give way to each other in between, so without turns every load would start, and then hold all of
//!   that until the last few were done. None would finish any sooner for it, since they share the same threads.
//! - **A streamed texture's larger levels wait behind everything else.** They take late turns at decoding, and have turns
//!   of their own from before they're read, so that few are held at once.
//! - **Reads from the browser share a budget.** Those do gain from overlapping, since most of a read is waiting, but
//!   only up to a point. A texture's size is known exactly by then, so it's textures that are counted.

use std::{
    collections::VecDeque,
    num::NonZero,
    pin::Pin,
    sync::{LazyLock, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

/// The turns that every decode shares: one for each thread that jobs run on by default, which on web is only the page's.
static DECODES: LazyLock<Turns> = LazyLock::new(|| {
    let is_web = cfg!(all(target_family = "wasm", target_os = "unknown"));
    let cores = std::thread::available_parallelism().map_or(1, NonZero::get);
    Turns::new(if is_web { 1 } else { cores.saturating_sub(1).max(1) })
});

/// The turns that later levels share: as many as can be decoded, and on web one more, to read while that one decodes.
#[cfg(feature = "basisu")]
static LATE_LEVELS: LazyLock<Turns> = LazyLock::new(|| {
    let is_web = cfg!(all(target_family = "wasm", target_os = "unknown"));
    Turns::new(if is_web { 2 } else { DECODES.total })
});

/// The bytes of textures that can be read from the browser at once. It fits two of 4096² with four 8-bit channels, and
/// more has been no faster for those or any smaller.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
static READS: Turns = Turns::new(128 * 1024 * 1024);

/// Waits for a turn at decoding, behind the loads that asked before.
///
/// It must be kept only by a future that goes on being polled, or the loads behind it never get theirs.
pub(crate) async fn take_decode_turn() -> Turn<'static> {
    DECODES.take(1).await
}

/// Waits for a turn at decoding, behind the loads that asked before and those that ask later, but for others that wait
/// here. It's for what a texture can do without for now.
///
/// The same goes for keeping it as for [`take_decode_turn`]'s.
#[cfg(feature = "basisu")]
pub(crate) async fn take_late_decode_turn() -> Turn<'static> {
    DECODES.take_late(1).await
}

/// Waits for a turn at loading a level that a texture can do without for now, which is held from before it's read until
/// it's decoded. Without it, every texture would read its largest level at once, and hold it until its turn came.
///
/// The same goes for keeping it as for [`take_decode_turn`]'s.
#[cfg(feature = "basisu")]
pub(crate) async fn take_late_level_turn() -> Turn<'static> {
    LATE_LEVELS.take(1).await
}

/// Waits until a texture of `bytes` can be read from the browser, behind the reads that asked before. One that's over
/// the whole budget is read alone.
///
/// The same goes for keeping it as for [`take_decode_turn`]'s.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) async fn take_read_turn(bytes: usize) -> Turn<'static> {
    READS.take(bytes).await
}

/// An amount to share, given out in the order it's asked for.
struct Turns {
    /// How much there is in all.
    total: usize,
    state: Mutex<State>,
}

struct State {
    /// How much of it nobody has.
    free: usize,

    /// Who's waiting, first come first.
    waiting: VecDeque<Waiter>,

    /// The next waiter's number.
    next_id: u64,
}

/// A future that's waiting.
struct Waiter {
    id: u64,
    amount: usize,
    waker: Waker,

    /// Whether it lets everyone who isn't go first.
    is_late: bool,
}

/// An amount that's been given out, which goes to the next in line once it's dropped.
#[must_use]
pub(crate) struct Turn<'a> {
    turns: &'a Turns,
    amount: usize,
}

/// The future that waits for an amount.
struct Take<'a> {
    turns: &'a Turns,
    amount: usize,

    /// Its number in the line, once it has joined it.
    id: Option<u64>,

    /// Whether it lets everyone who isn't go first.
    is_late: bool,
}

impl State {
    /// Returns how many at the front of the line there's enough for, all together.
    fn ready(&self) -> usize {
        let mut left = self.free;
        self.waiting
            .iter()
            .take_while(|waiter| {
                let rest = left.checked_sub(waiter.amount);
                left = rest.unwrap_or(left);
                rest.is_some()
            })
            .count()
    }

    /// Returns where someone new joins the line: at its end, or ahead of those who are late.
    fn next_place(&self, is_late: bool) -> usize {
        let late = self.waiting.iter().position(|waiter| waiter.is_late);
        late.filter(|_| !is_late).unwrap_or(self.waiting.len())
    }

    /// Returns whether there's enough for `amount` once the first `ahead` in line have theirs.
    fn has_room(&self, amount: usize, ahead: usize) -> bool {
        self.waiting.iter().take(ahead).map(|waiter| waiter.amount).fold(amount, usize::saturating_add) <= self.free
    }
}

impl Turns {
    /// Returns this much to share, all of it free.
    const fn new(total: usize) -> Self {
        Self { total, state: Mutex::new(State { free: total, waiting: VecDeque::new(), next_id: 0 }) }
    }

    /// Returns a future that waits for `amount`, or for all there is if that's less.
    fn take(&self, amount: usize) -> Take<'_> {
        Take { turns: self, amount: amount.min(self.total), id: None, is_late: false }
    }

    /// Returns a future that waits as [`take`](Self::take)'s does, but behind all of those.
    #[cfg(any(test, feature = "basisu"))]
    fn take_late(&self, amount: usize) -> Take<'_> {
        Take { is_late: true, ..self.take(amount) }
    }

    /// Locks the state, which is never left half changed.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state, then wakes everyone at the front of the line that there's now enough for.
    ///
    /// Some may have been woken already, which does no harm. Doing it after every change means that a turn can't be
    /// lost with a waiter that's dropped between being woken and taking it.
    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        let wakers: Vec<_> = state.waiting.iter().take(state.ready()).map(|waiter| waiter.waker.clone()).collect();
        drop(state);
        wakers.into_iter().for_each(Waker::wake);
    }
}

impl<'a> Future for Take<'a> {
    type Output = Turn<'a>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let (turns, amount, is_late) = (self.turns, self.amount, self.is_late);
        let mut state = turns.lock();
        let place = self.id.and_then(|id| state.waiting.iter().position(|waiter| waiter.id == id));

        // Nobody goes ahead of the line, even with something small enough to fit now, or a large one could wait forever.
        let joins_at = state.next_place(is_late);
        let is_ready = place.map_or_else(|| state.has_room(amount, joins_at), |place| place < state.ready());
        if is_ready {
            if let Some(place) = place {
                state.waiting.remove(place);
            }
            state.free -= amount;
            self.id = None;
            return Poll::Ready(Turn { turns, amount });
        }

        let waker = context.waker().clone();
        if let Some(place) = place {
            state.waiting[place].waker = waker;
        } else {
            let id = state.next_id;
            state.next_id += 1;
            state.waiting.insert(joins_at, Waiter { id, amount, waker, is_late });
            self.id = Some(id);
        }
        Poll::Pending
    }
}

impl Drop for Take<'_> {
    fn drop(&mut self) {
        // It's still in line if it was dropped before its turn, such as with a cancelled job.
        if let Some(id) = self.id {
            self.turns.change(|state| state.waiting.retain(|waiter| waiter.id != id));
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.turns.change(|state| state.free += self.amount);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        pin::pin,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        task::Wake,
    };

    use super::*;

    /// Counts how often it's woken.
    #[derive(Default)]
    struct Count(AtomicUsize);

    impl Wake for Count {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    impl Count {
        /// Returns how often it was woken since the last time.
        fn woken(&self) -> usize {
            self.0.swap(0, Ordering::Relaxed)
        }

        /// Polls a future with this as its waker.
        fn poll<'a>(self: &Arc<Self>, take: Pin<&mut Take<'a>>) -> Option<Turn<'a>> {
            match take.poll(&mut Context::from_waker(&Waker::from(Arc::clone(self)))) {
                Poll::Ready(turn) => Some(turn),
                Poll::Pending => None,
            }
        }
    }

    /// Returns how many turns are free, and how many futures are waiting.
    fn counts(turns: &Turns) -> (usize, usize) {
        let state = turns.lock();
        (state.free, state.waiting.len())
    }

    #[test]
    fn turns_go_round_in_order_and_only_the_next_is_woken() {
        let turns = Turns::new(1);
        let (first, second, third) = (Arc::<Count>::default(), Arc::<Count>::default(), Arc::<Count>::default());
        let (mut a, mut b, mut c) = (pin!(turns.take(1)), pin!(turns.take(1)), pin!(turns.take(1)));

        let turn = first.poll(a.as_mut()).expect("nobody else has one");
        assert!(second.poll(b.as_mut()).is_none());
        assert!(third.poll(c.as_mut()).is_none());
        // Asking again doesn't lose a place.
        assert!(second.poll(b.as_mut()).is_none());

        drop(turn);
        assert_eq!((second.woken(), third.woken()), (1, 0));
        // Neither the one behind nor a newcomer gets in first.
        assert!(third.poll(c.as_mut()).is_none());
        assert!(first.poll(pin!(turns.take(1))).is_none());
        let turn = second.poll(b.as_mut()).expect("it's next");
        assert_eq!(third.woken(), 0);
        drop(turn);
        assert_eq!(third.woken(), 1);
        assert!(third.poll(c.as_mut()).is_some());
    }

    #[test]
    fn everyone_goes_before_the_late_ones_who_go_in_order() {
        let turns = Turns::new(1);
        let count = Arc::<Count>::default();
        let turn = count.poll(pin!(turns.take_late(1))).expect("nobody else is waiting");
        let (mut late, mut later) = (pin!(turns.take_late(1)), pin!(turns.take_late(1)));
        let (mut first, mut second) = (pin!(turns.take(1)), pin!(turns.take(1)));
        for take in [late.as_mut(), later.as_mut(), first.as_mut(), second.as_mut()] {
            assert!(count.poll(take).is_none());
        }
        drop(turn);
        for next in 0..4 {
            let takes = [first.as_mut(), second.as_mut(), late.as_mut(), later.as_mut()];
            // Whoever isn't next is still waiting.
            let turns: Vec<_> =
                takes.into_iter().enumerate().skip(next).rev().map(|(at, take)| (at, count.poll(take))).collect();
            assert!(turns.iter().all(|(at, turn)| turn.is_some() == (*at == next)), "{next}");
        }
        assert_eq!(counts(&turns), (1, 0));
    }

    #[test]
    fn a_dropped_waiter_passes_its_turn_on() {
        let turns = Turns::new(1);
        let (count, last) = (Arc::<Count>::default(), Arc::<Count>::default());
        let turn = count.poll(pin!(turns.take(1))).expect("nobody else has one");
        let mut c = pin!(turns.take(1));
        {
            let mut b = pin!(turns.take(1));
            assert!(count.poll(b.as_mut()).is_none());
            assert!(last.poll(c.as_mut()).is_none());
            // It's woken for its turn, and never takes it.
            drop(turn);
            assert_eq!((count.woken(), last.woken()), (1, 0));
        }
        assert_eq!(last.woken(), 1);
        assert!(last.poll(c.as_mut()).is_some());
        assert!(count.poll(pin!(turns.take(1))).is_some(), "every turn is free again");
    }

    #[test]
    fn as_many_go_at_once_as_there_are_turns() {
        let turns = Turns::new(2);
        let count = Arc::<Count>::default();
        let a = count.poll(pin!(turns.take(1))).expect("there are two");
        let b = count.poll(pin!(turns.take(1))).expect("there are two");
        let (mut c, mut d) = (pin!(turns.take(1)), pin!(turns.take(1)));
        assert!(count.poll(c.as_mut()).is_none());
        assert!(count.poll(d.as_mut()).is_none());
        drop((a, b));
        // Either can go first, since there's one for both.
        let d = count.poll(d.as_mut()).expect("there's one for each");
        assert!(count.poll(c.as_mut()).is_some());
        drop(d);
        assert_eq!(counts(&turns), (2, 0));
    }

    #[test]
    fn sizes_share_what_there_is_without_going_ahead_of_the_line() {
        let turns = Turns::new(10);
        let (large, small) = (Arc::<Count>::default(), Arc::<Count>::default());
        let six = small.poll(pin!(turns.take(6))).expect("it's all free");
        let (mut five, mut three, mut two) = (pin!(turns.take(5)), pin!(turns.take(3)), pin!(turns.take(2)));
        assert!(large.poll(five.as_mut()).is_none());
        // They'd fit in the 4 that are left, but came later.
        assert!(small.poll(three.as_mut()).is_none());
        assert!(small.poll(two.as_mut()).is_none());

        // There's enough for all three.
        drop(six);
        assert_eq!((large.woken(), small.woken()), (1, 2));
        let five = large.poll(five.as_mut()).expect("it fits");
        let held = (small.poll(three.as_mut()).expect("it fits"), small.poll(two.as_mut()).expect("it fits"));
        assert_eq!(counts(&turns), (0, 0));
        drop((five, held));
        assert_eq!(counts(&turns), (10, 0));
    }

    #[test]
    fn more_than_there_is_goes_alone() {
        let turns = Turns::new(10);
        let count = Arc::<Count>::default();
        let one = count.poll(pin!(turns.take(1))).expect("it's all free");
        let mut huge = pin!(turns.take(usize::MAX));
        assert!(count.poll(huge.as_mut()).is_none());
        drop(one);
        let huge = count.poll(huge.as_mut()).expect("nobody else has any");
        assert!(count.poll(pin!(turns.take(1))).is_none());
        drop(huge);
        assert_eq!(counts(&turns), (10, 0));
    }

    #[test]
    fn threads_never_have_more_turns_than_there_are() {
        let (turns, busy) = (Turns::new(3), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    for _ in 0..500 {
                        let mut take = pin!(turns.take(1));
                        let turn = loop {
                            if let Some(turn) = geeb_core_files::poll_once(take.as_mut()) {
                                break turn;
                            }
                            std::thread::yield_now();
                        };
                        assert!(busy.fetch_add(1, Ordering::SeqCst) < 3);
                        std::thread::yield_now();
                        busy.fetch_sub(1, Ordering::SeqCst);
                        drop(turn);
                    }
                });
            }
        });
        assert_eq!(counts(&turns), (3, 0));
    }
}
