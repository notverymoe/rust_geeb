# Jobs: async-task, async-executor and futures-lite

**Checked:** 2026-12-15. **For:** the job system, under both drivers ([files.md](../design/files.md), "The executor"). All three are smol-rs crates, Apache-2.0 OR MIT.

## async-task

- **`async-task` 4.8.0** (2026-12-03) holds the task state machine, the wakers and cancellation. Its extensive `unsafe` stays out of GEEB's crates.
- **Pin 4.8.0 or later.** It came after two and a half years without a release and fixes undefined behaviour in 4.7.1:
  - a Stacked Borrows violation in local tasks (#113);
  - a use-after-free when the schedule function panics in `Task::detach` (#114);
  - unsound metadata, now requiring `M: Send + Sync + 'static` on `Builder::spawn` (#116);
  - `cancel().await` hanging or returning early when the future panicked (#119).
- **Shape:** a `Task<T>` is the handle and itself a future. `FallibleTask` resolves to `None` instead of panicking when the task was dropped unfinished, as at shutdown. `Task::is_finished` reports completion without polling.
- **Cancellation:** dropping a `Task` cancels it, and `detach()` opts out. Cancelling schedules the task once more, and that run drops the future, so the drop happens where the executor runs it: on a worker natively, in a later drain on web. `cancel().await` waits until the task has stopped.

## async-executor

- **`async-executor` 1.14.1** (2026-11-02). 1.14.0 (2026-02-15) was yanked for a use-after-free, so its `unsafe` has a recent soundness record: stay on 1.14.1 or later. It requires only `async-task` 4.4, so the 4.8 pin is GEEB's own.
- **Dependencies:** `async-task`, `concurrent-queue` (with `crossbeam-utils`, shared with rayon), `fastrand`, `futures-lite`, `pin-project-lite` and `slab`. On wasm it turns on `futures-lite`'s `std`. No build scripts or proc macros of its own.
- **Panics propagate:** every spawn uses `propagate_panic(true)`, so a job's panic is raised again where its handle is polled. Web builds abort on panic, so nothing is caught there.
- **Driving it:**
  - `run(future)` runs tasks until the future completes, yielding every 200 tasks. Native workers each block on it.
  - `try_tick()` runs one queued task, if any.
  - `tick()` runs one task, sleeping until one is queued.
- **No schedule hook.** When a task is queued, the executor only wakes one sleeping `tick()` or `run()` future. A drain could learn of wakes by keeping one `tick()` pending, but `try_tick()` wakes a sleeper each time it takes a task, posting redundant messages. So GEEB's web runner uses async-task directly, whose schedule function is the hook: it must be `Send + Sync + 'static`, even for `spawn_local`.
- **Many jobs that allocate at once wait on each other in glibc,** not in the executor. Each worker's arena starts small and asks the kernel for memory in small steps. `shadows_hybrid`'s still volumes, 692 jobs of a tenth of a millisecond, are 62 ms of work on one core and 240 over 31 workers of the 5950X, and 76 with `MALLOC_TOP_PAD_=8388608` (2026-12-28). They're still done in 8.4 ms, against 64, so nothing in GEEB works around it.
- **On web, the drain isn't a microtask:** microtasks run to exhaustion before the browser renders, so a chain of wakes would starve the frame. A `MessageChannel` message (or `scheduler.postTask`) runs the drain between frames. The VFS's browser futures still finish through `wasm-bindgen-futures` microtasks, which is safe because their wakers only enqueue.

## futures-lite

- **`futures-lite` 2.7.0** (2026-12-02): combinators such as `yield_now`, `zip` and `race`, and `block_on`. Its `std` feature adds `fastrand`, `futures-io`, `memchr` and `parking`.
- **No `join_all`.** Inside a job, spawning each future through the `JobCtx` and awaiting the tasks in turn gives it, and the futures run in parallel natively.
- **`block_on` parks the thread,** which the web's main thread can't do; only native workers use it.

## Rayon, for native batch jobs

Batch jobs were deferred from B3 (2026-12-20). Rayon stays in the workspace dependencies, though no crate uses it yet; this stands for when they return.

Batch jobs split one job's work across cores natively, behind GEEB's own chunked API; on web the chunks run in order, with a yield between. These are rayon 1.12.0 (2026-04-13) and rayon-core 1.13.0 (2025-08-12), checked in their source.

- **What it costs:**
  - six crates (rayon, rayon-core, either, crossbeam-deque, -epoch and -utils), with extensive `unsafe`;
  - no proc macros, and two trivial build scripts: rayon-core's only claims the `links` key, and crossbeam-utils' checks the target for missing atomics;
  - in a test binary, about 40 KB natively. It's a native-only dependency, so the web pays nothing.
- **Called from a thread outside its pool,** as a job's worker is, rayon injects the work and blocks the caller on a mutex-and-condvar latch until it's done, without spinning. The batch's borrows from the job stay valid, and a panic in a chunk comes back out in the caller.
- **Idle workers spin** for 32 yield rounds before sleeping, so a burst of work each frame costs a little CPU each frame. The idle-CPU problem that took Bevy off rayon in 2020 predates rayon 1.4.0 (2020-08-24), whose scheduler wakes threads only for new work.
- **Work stealing nests work:** a rayon worker waiting in a `join` can run another chunk on its stack. That delays the waiting chunk, and deadlocks if it holds a lock the stolen work needs.
- **A panic in `rayon::spawn` with no `panic_handler` aborts** the process; `scope` and `join` propagate instead.
- **On web an explicit pool fails,** and the global pool runs everything inline in the caller without yielding, which is why web takes its own path.
