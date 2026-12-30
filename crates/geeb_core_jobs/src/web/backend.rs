//! The web runner: jobs run on the main thread, drained from each `Jobs`'s
//! queue. While the page is visible, they run up to a point in each frame,
//! and for at least a minimum, through a message on the instance's own
//! `MessageChannel`, and then in the browser's idle time, through idle
//! callbacks. While it's hidden, each message drains for a fixed slice and
//! posts the next.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use async_task::{Runnable, Task};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{IdleDeadline, MessageChannel, MessagePort, VisibilityState, js_sys::Function};
use web_time::Instant;

use super::budget::{DrainBudget, NextDrain};
use crate::{
    JobsSettings, Tick,
    common::{JobHandleInner, deadline::update_task_deadline_at},
};

/// How long a job runs within a drain before
/// [`yield_if_due`](crate::yield_if_due) gives way, so jobs take turns.
/// The drain's own deadline still caps it. Firefox rounds
/// `performance.now()` to 1 ms, so a shorter slice wouldn't be kept.
const SLICE: Duration = Duration::from_millis(2);

/// How long one drain may run while the page is hidden. Short enough that the
/// page still answers events, such as becoming visible again.
const HIDDEN_SLICE: Duration = Duration::from_millis(10);

/// Tells apart each `Jobs`'s handles in the registry.
static NEXT_ID: AtomicU32 = AtomicU32::new(0);

/// The JS handles a `Jobs`'s drains need, kept in the registry.
struct Handles {
    /// The sending end of the instance's channel, which posts a drain.
    sender: MessagePort,

    /// The instance's idle callback, passed to each request for idle time.
    on_idle: Function,
}

thread_local! {
    /// Each `Jobs`'s handles, by id. The schedule function must be `Send`,
    /// and JS handles aren't, so drains and wakes find them here.
    static REGISTRY: RefCell<HashMap<u32, Handles>> = RefCell::new(HashMap::new());
}

/// One `Jobs`'s runner state.
#[derive(Debug)]
struct Shared {
    /// This instance's key in `REGISTRY`.
    id: u32,

    /// Woken jobs, in the order they were woken.
    queue: Mutex<VecDeque<Runnable>>,

    /// Set while a drain message is in flight.
    posted: AtomicBool,

    /// Set while a drain runs, when a woken job only needs queueing.
    draining: AtomicBool,

    /// The outstanding request for idle time, if any.
    idle_request: Mutex<Option<u32>>,

    /// How long drains may run.
    budget: Mutex<DrainBudget>,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, VecDeque<Runnable>> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn idle_request(&self) -> MutexGuard<'_, Option<u32>> {
        self.idle_request.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn budget(&self) -> MutexGuard<'_, DrainBudget> {
        self.budget.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Posts a drain, unless one is running, which picks up anything queued,
    /// or already posted.
    fn request_drain(&self) {
        if self.draining.load(Ordering::Relaxed) || self.posted.swap(true, Ordering::Relaxed) {
            return;
        }
        REGISTRY.with_borrow(|registry| {
            // Gone once the `Jobs` is dropped, when nothing needs draining.
            if let Some(handles) = registry.get(&self.id) {
                // Posting null can't fail: there's nothing to clone.
                let _ = handles.sender.post_message(&JsValue::NULL);
            }
        });
    }

    /// Asks for the browser's next idle period, unless already asked.
    fn request_idle(&self) {
        let mut request = self.idle_request();
        if request.is_some() {
            return;
        }
        let Some(window) = web_sys::window() else {
            return;
        };
        REGISTRY.with_borrow(|registry| {
            if let Some(handles) = registry.get(&self.id) {
                // A browser without idle callbacks fails here; jobs then run
                // only for their share of each frame.
                *request = window.request_idle_callback(&handles.on_idle).ok();
            }
        });
    }

    /// Runs queued jobs until the queue empties or the allowance runs out,
    /// then arranges the next drain if work is left. `idle` is the idle time
    /// left, for a drain run from an idle callback. A job woken while this
    /// runs is queued and can run in the same drain, so a chain of awaits
    /// doesn't wait a drain for each.
    fn drain(&self, idle: Option<Duration>) {
        self.draining.store(true, Ordering::Relaxed);

        let hidden = is_hidden();
        let start = Instant::now();
        let deadline = start + self.budget().allowance(start, hidden, idle);
        while let Some(now) = Some(Instant::now()).filter(|&now| now < deadline) {
            // Popped under a short lock: a job woken while it runs is queued
            // through the same lock, which on web panics if taken twice.
            let Some(runnable) = self.queue().pop_front() else {
                break;
            };
            // This run's slice, from the clock reading the loop just took.
            update_task_deadline_at(now, SLICE, Some(deadline));
            runnable.run();
        }

        self.draining.store(false, Ordering::Relaxed);
        let work_left = !self.queue().is_empty();
        let next = self.budget().drain_ended(start.elapsed(), hidden, work_left);
        match next {
            NextDrain::None => {}
            NextDrain::Post => self.request_drain(),
            NextDrain::Idle => self.request_idle(),
        }
    }

    /// Drains on a message: a wake, a frame's share, or the next hidden
    /// slice.
    fn on_message(&self) {
        self.posted.store(false, Ordering::Relaxed);
        self.drain(None);
    }

    /// Drains in an idle period, for the idle time the browser reports left.
    fn on_idle(&self, deadline: &IdleDeadline) {
        *self.idle_request() = None;
        let idle = Duration::from_secs_f64(deadline.time_remaining().max(0.0) / 1000.0);
        self.drain(Some(idle));
    }
}

/// Returns whether the page is hidden, when frames stop or slow to about one
/// a second.
fn is_hidden() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.visibility_state() == VisibilityState::Hidden)
}

/// Returns the schedule function for jobs of `shared`: it queues a woken job
/// and posts a drain. It holds only a weak reference, so jobs never keep
/// their runner alive, and a wake after the `Jobs` is gone drops the runnable,
/// cancelling the job.
fn schedule_fn(shared: &Arc<Shared>) -> impl Fn(Runnable) + Send + Sync + 'static {
    let shared = Arc::downgrade(shared);
    move |runnable| {
        if let Some(shared) = shared.upgrade() {
            shared.queue().push_back(runnable);
            shared.request_drain();
        }
    }
}

/// Queues `job` on `shared`, giving it a context for spawning sub-jobs of
/// its own, and returns its task. The cart's jobs and their sub-jobs both
/// start here.
fn spawn_task<T, F>(shared: &Arc<Shared>, job: impl FnOnce(JobWebCtx) -> F) -> Task<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let future = job(JobWebCtx { shared: Arc::downgrade(shared) });
    let (runnable, task) = async_task::spawn(future, schedule_fn(shared));
    // Queued, never run here: the caller is the cart's callback or a running
    // job. A sub-job queued during a drain can still run in that drain.
    runnable.schedule();
    task
}

/// The runner's side of a job, for the work it does inside itself.
pub(crate) struct JobWebCtx {
    /// Weak, so a job holding its context doesn't keep the runner alive.
    shared: Weak<Shared>,
}

impl JobWebCtx {
    /// Spawns a sub-job of the running job onto the same queue, and returns
    /// its task.
    pub(crate) fn do_spawn<T, F>(&self, job: impl FnOnce(JobWebCtx) -> F) -> Task<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        // A job only runs inside its runner's drain, and a dropped runner
        // empties its queue first, so the runner is there whenever a job is.
        let shared = self.shared.upgrade().expect("a running job's runner is alive");
        spawn_task(&shared, job)
    }
}

/// The web runner behind [`Jobs`](crate::Jobs).
#[derive(Debug)]
pub(crate) struct JobsWebBackend {
    /// The runner's name, from `Jobs::new`.
    #[allow(dead_code, reason = "identifies the runner in its Debug output")]
    name: String,

    /// The current tick, which the cart's handles compare against.
    tick: Tick,

    /// The runner's state, shared with its drains and its jobs' wakes.
    shared: Arc<Shared>,

    /// The receiving end of this instance's channel, whose handler drains.
    receiver: MessagePort,

    /// The message handler, kept for as long as the port can call it.
    #[allow(dead_code, reason = "held so the browser can call it until the runner is dropped")]
    on_message: Closure<dyn FnMut()>,

    /// The idle callback, kept for as long as a request can call it.
    #[allow(dead_code, reason = "held so the browser can call it until the runner is dropped")]
    on_idle: Closure<dyn FnMut(IdleDeadline)>,
}

impl JobsWebBackend {
    /// Starts the runner: its channel, its message handler and idle callback,
    /// and its entry in the registry.
    pub(crate) fn new(name: &str, settings: JobsSettings) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let shared = Arc::new(Shared {
            id,
            queue: Mutex::new(VecDeque::new()),
            posted: AtomicBool::new(false),
            draining: AtomicBool::new(false),
            idle_request: Mutex::new(None),
            budget: Mutex::new(DrainBudget::new(settings.min_budget, HIDDEN_SLICE)),
        });

        let on_message = Closure::<dyn FnMut()>::new({
            let shared = Arc::clone(&shared);
            move || shared.on_message()
        });
        let on_idle = Closure::<dyn FnMut(IdleDeadline)>::new({
            let shared = Arc::clone(&shared);
            move |deadline: IdleDeadline| shared.on_idle(&deadline)
        });

        let channel = MessageChannel::new().expect("MessageChannel is available");
        let receiver = channel.port1();
        // Setting the handler also starts the port.
        receiver.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        REGISTRY.with_borrow_mut(|registry| {
            let handles =
                Handles { sender: channel.port2(), on_idle: on_idle.as_ref().unchecked_ref::<Function>().clone() };
            registry.insert(id, handles);
        });

        Self { name: name.to_owned(), tick: Tick::new(), shared, receiver, on_message, on_idle }
    }

    /// Advances the tick. While the page is hidden, it also posts a drain if
    /// work is left: frames, which otherwise restart work left waiting, stop
    /// in a hidden tab, and fallback ticks don't.
    pub(crate) fn advance_tick(&mut self) {
        self.tick = self.tick.next();
        if !self.shared.queue().is_empty() && is_hidden() {
            self.shared.request_drain();
        }
    }

    /// Returns the current tick.
    #[must_use]
    pub(crate) const fn tick(&self) -> Tick {
        self.tick
    }

    /// Starts a frame: its minimum refills, and work left waiting is drained
    /// once the cart is done, up to its share, idle time or not. Called on
    /// every redraw, those that only draw included, before the cart runs.
    pub(crate) fn frame_started(&self) {
        self.shared.budget().frame_started(Instant::now());
        if !self.shared.queue().is_empty() {
            self.shared.request_drain();
        }
    }

    /// Sets the least time jobs get each frame while the page is visible,
    /// such as more behind a loading screen in a cart that fills its frames.
    /// It applies to the current frame too, so raising it drains waiting work
    /// at once.
    pub(crate) fn set_min_budget(&self, budget: Duration) {
        self.shared.budget().set_minimum(budget);
        if !self.shared.queue().is_empty() {
            self.shared.request_drain();
        }
    }

    /// Does nothing: a job's panic aborts on web, ending the run where it
    /// happened.
    #[allow(clippy::unused_self, reason = "matches the native signature, so the runtime calls both alike")]
    pub(crate) const fn raise_pending_panic(&self) {}

    /// Spawns one of the cart's jobs, whose handle shows its result from the
    /// tick after this one.
    pub(crate) fn do_spawn<T, F>(&self, job: impl FnOnce(JobWebCtx) -> F) -> JobHandleInner<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        JobHandleInner::new(spawn_task(&self.shared, job), self.tick)
    }
}

impl Drop for JobsWebBackend {
    fn drop(&mut self) {
        REGISTRY.with_borrow_mut(|registry| {
            registry.remove(&self.shared.id);
        });
        // Cancelled before the closures go, so neither handler can run after.
        let request = self.shared.idle_request().take();
        if let (Some(request), Some(window)) = (request, web_sys::window()) {
            window.cancel_idle_callback(request);
        }
        self.receiver.set_onmessage(None);
        self.receiver.close();

        // Taken out, then dropped after the lock: dropping a runnable cancels
        // its job, and dropping that job's future can wake others, which
        // queues them through the same lock.
        let queued = std::mem::take(&mut *self.shared.queue());
        drop(queued);
    }
}

#[cfg(test)]
mod tests {
    use std::{future::poll_fn, pin::pin};

    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

    use super::*;
    use crate::yield_if_due;

    wasm_bindgen_test_configure!(run_in_browser);

    /// Every poll so far: which job it was, and how long it ran.
    type Polls = Arc<Mutex<Vec<(usize, Duration)>>>;

    /// Spawns a job that never finishes and only gives way when it's due.
    #[must_use]
    fn spawn_busy(backend: &JobsWebBackend, index: usize, polls: &Polls) -> JobHandleInner<()> {
        let polls = Arc::clone(polls);
        backend.do_spawn(move |_| async move {
            let mut work = pin!(async {
                loop {
                    yield_if_due().await;
                }
            });
            poll_fn(|cx| {
                let started_at = Instant::now();
                let poll = work.as_mut().poll(cx);
                polls.lock().expect("no test panics with it").push((index, started_at.elapsed()));
                poll
            })
            .await;
        })
    }

    #[wasm_bindgen_test]
    fn a_job_gives_way_when_its_drain_ends_before_its_slice() {
        let backend = JobsWebBackend::new("test", JobsSettings { min_budget: SLICE / 4, ..JobsSettings::default() });
        let polls = Polls::default();
        let _job = spawn_busy(&backend, 0, &polls);
        for _ in 0..20 {
            backend.shared.budget().frame_started(Instant::now());
            backend.shared.drain(None);
        }
        // Any one can be held up by the machine, but without the cap, none is far under a slice.
        let shortest = polls.lock().expect("no job panicked").iter().map(|&(_, ran)| ran).min();
        let shortest = shortest.expect("the job ran");
        assert!(shortest < SLICE / 2, "{shortest:?}");
    }

    #[wasm_bindgen_test]
    fn jobs_take_turns_within_a_drain() {
        let backend = JobsWebBackend::new("test", JobsSettings { min_budget: SLICE * 10, ..JobsSettings::default() });
        let polls = Polls::default();
        let _jobs = [0, 1].map(|index| spawn_busy(&backend, index, &polls));
        // The machine can hold a poll up for a whole drain, but not every time.
        let has_shared = (0..20).any(|_| {
            let before = polls.lock().expect("no job panicked").len();
            backend.shared.budget().frame_started(Instant::now());
            backend.shared.drain(None);
            polls.lock().expect("no job panicked").len() >= before + 2
        });
        let order: Vec<_> = polls.lock().expect("no job panicked").iter().map(|&(index, _)| index).collect();
        assert!(has_shared, "{order:?}");
        assert!(order.iter().enumerate().all(|(turn, &index)| index == turn % 2), "{order:?}");
    }
}
