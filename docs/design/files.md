# Files, jobs and saves

**Status:** the VFS and NVRAM are built (B2), in `geeb-core-files`, reached through `CartCtx::files` with the types in `geeb::files`. Load jobs and the executor are built (B3), in `geeb-core-jobs`, reached through `CartCtx::spawn` with the types in `geeb::jobs`. Checkpoints and the lifecycle around saves come in B4, and their section is the constraints going in. The code has the exact signatures.

## The VFS

- **One namespace:** `/data/` (read-only) and `/save/` are mounts in one tree, and the leading `/` is optional. Paths are `relative-path`'s, re-exported as `geeb::files::path` (`Path`, `PathBuf` and the rest). Making a path never fails, as in std; the read or write checks it: normalised, the first component names the mount, `..` can't climb above the root, and no component holds `\` or `:`, which Windows reads as a separator, a drive or a stream.
- **Exact case natively; on web, whatever the storage does.** Natively, each read and write walks the path's components against the directory entries, so a path that only works on a case-insensitive filesystem fails on every one. A mismatch is `NotFound` with the path as it exists as a hint, and a write is refused rather than making a second file that differs in case.
- **On web nothing checks case.** OPFS is case-sensitive in Firefox and Chrome but follows the host's filesystem in WebKit ([web.md](../notes/web.md)), and `/data/` is whatever the server does. `/data/` is the same folder natively, so a native run catches a wrong-case path before it reaches a web host; `/save/` paths are the cart's own. A check is possible for OPFS, by listing each directory on the way, but only matters in WebKit; one for `/data/` would need a manifest of its names built by the scripts, since HTTP lists no directories.
- **Reads and writes are futures:** `read_bytes`, `read_string` and `write_bytes`, which takes anything that becomes bytes. Each future owns what it needs (`Send + 'static`), so it can outlive the callback and move into a job. A path error is found when the future is made and comes out of its first poll, with no I/O. Carts await them in jobs, whose context lends the files; `geeb` polls its own captures each tick with `poll_once`, which isn't public. Natively a cart may block on one, on web never.
- **`read_range` reads part of a file,** with the whole file's length, for one that's of use before all of it is there. A range past the end gives what there is, so a header can be read without knowing the length, and an empty one gives the length alone. Natively it seeks. On web, `/data/` is asked for with a `Range` header, and `/save/` is a slice of the file.
  - **A server that doesn't take ranges still works:** it sends the whole file, which is cut before it reaches the cart's memory. So does one that answers with another range than the one asked for, or on another origin doesn't expose `Content-Range`, at the cost of a second request.
  - **Nothing ties two reads together,** so a file replaced between them can give parts that don't match. A length that changed is a sign of it.
- **In the order asked:** natively one I/O thread does every read and write from a queue. On web, `/save/` operations take turns in the same order, since browser tasks interleave at every `await` and OPFS orders nothing itself; `/data/` fetches run side by side, since nothing writes there.
- **Dropping a read's future cancels it** if it hasn't started. **A write always goes ahead,** since a cart that asked to save expects the save.
- **Writes are atomic:** natively a temporary file beside the target, synced, then renamed over it, with the directory synced on Unix; on web a writable stream, which replaces the file only on `close()`. An interrupted write leaves the earlier file.
- **Errors say what a cart does about them:** `FilesError::NotFound` (carry on without the file; a web 404 lands here too), `InvalidPath` (a bug in the cart: an unknown mount, a path above the root, a bad component, a write to `/data/`), or `Failed` (the platform, with a non-exhaustive `PlatformError` as the source). Text that isn't UTF-8 is `Failed` with an I/O error of kind `InvalidData`, as `std::fs::read_to_string` reports it.
- **No caching by path;** carts cache if they want. On web, `/data/` goes through the browser's HTTP cache, which the host's headers control ([web.md](../notes/web.md)).
- **Later:** mod overlays over `/data/`, native only.

## NVRAM

- **One synchronous blob per cart,** at most `NVRAM_CAP` (64 KiB), read from storage on every call: `read_nvram`, `read_nvram_string` and `write_nvram`. It holds the state a checkpoint needs, since a write is stored when the call returns; checkpoints write NVRAM and nothing else. Anything larger goes in `/save/`, and NVRAM over the cap is `NvramError::TooLarge`.
- **Natively** it's a file beside the save directory, named after it (`save.nvram` beside `save/`), out of `/save/`'s reach, written atomically.
- **On web** it's one `localStorage` value, as base64, under the cart's storage prefix. A refused `setItem` leaves the old value, so one value needs no temporary key ([web.md](../notes/web.md)).

## Where the files live

- **Identity:** `geeb_main!` takes the cart's qualifier, organization and application. Natively they name the per-user data directory, through `directories`: Linux uses the application alone, lowercased and without whitespace, so it must be distinctive; Windows nests it under the organization. On web the non-empty parts, joined with `.`, name the cart's OPFS directory and prefix its `localStorage` keys. An empty application, or a part that's `.` or `..` or holds `/`, `\` or `:`, is a fatal error at startup, since `directories` puts the parts into paths unchanged.
- **Native directories:** `CartConfig::files` gives `/data/`, `/save/` and the capture directory each a base (`DirBaseNative`: the per-user data directory, the executable's directory, the working directory, or none for an absolute path) and a directory under it. By default, `data/` beside the executable, `save/` in the per-user data directory, and `captures/` in the working directory.
- **Overrides, in order:**
  1. `GEEB_DATA_DIR`, `GEEB_SAVE_DIR` and `GEEB_CAPTURE_DIR` win as given: an absolute path as it is, a relative one from the working directory. An empty one counts as unset.
  2. Otherwise, when Cargo runs the cart, the executable's directory means the cart's package directory, and the per-user data directory means `appdata/<application>/` beside the executable in `target`. That keeps development saves out of the real per-user directory and apart from an installed build's; debug and release keep separate saves, and `cargo clean` wipes them. The working directory is left alone.
  3. Otherwise, the settings as they are.
- **Cargo is detected at runtime,** from `CARGO_MANIFEST_DIR`, which `cargo run` and `cargo test` set for the program in any profile, as Bevy finds its assets. Nothing is baked into a binary, and a shipped build falls through to the executable's directory. A debugger that runs the binary itself sets `GEEB_DATA_DIR` instead.
- **No directory is checked at startup:** a read from a missing directory is `NotFound`, and the first write into one creates it. The resolved directories are logged at startup.
- **On web,** `/data/` is fetched from `data/` beside the page, or under a remote base (`DirBaseWeb`), with each component URL-encoded; `/save/` is OPFS, in the cart's own directory. `scripts/web/serve.sh` links the cart's `data/` beside the page, takes range requests unless it's run with `RANGES=0`, and `scripts/package.sh` copies it into both builds.
- **Captures** go through the files too, outside the VFS: natively into the capture directory, numbered on the I/O thread; on web as a download ([loop.md](loop.md), "Frame capture").

## Load jobs

- **Loading is async Rust, and only jobs await.** The cart's callbacks stay synchronous, so the async surface stays small.
- **A job returns whatever the cart wants,** from one image to a whole level. Dependencies, such as a glTF's buffers, are just more awaits, and loaders produce CPU data only. Carts upload it in any callback.
- **Pull, not push:** `CartCtx::spawn` returns a `JobHandle` that the cart polls with `try_recv` and the current `Tick`. Taking the result empties the handle, so it can sit in a field and still hand its result over once. A cart that wants push sends from its jobs into a channel of its own, which has no delay.
- **Results show from the tick after the spawn,** natively too. A handle records the tick it was spawned in and hides a finished result until a later one, so no platform gives same-tick results ([loop.md](loop.md), "Ticks and draws"). Later results land whenever they finish, mid-tick included natively; the delay is there to stop busy loops, not to make the platforms identical.
- **`spawn_with` returns something at once as well,** which is for a job with something to give before it's done, such as a level's progress as it loads. Its closure returns a value with the future, usually the receiving end of a channel. That's no more than `spawn` could do already, since every closure runs before the spawn returns.
- **Many results:** `JobSet` holds handles under the cart's own keys, and `drain_ready` hands back those that finished, in one pass a tick.
- **Never wait for a job inside a callback.** On web it hangs the page, because the job can't progress while the frame runs, and because of the delay, waiting on a job spawned in the same tick hangs natively too. In debug builds, a handle polled 400 times within one tick warns once.
- **Dropping a handle, or a set, cancels its jobs,** at their next yield. So cancellation follows ownership: a cancelled job drops the handles it holds. Handles are `#[must_use]`, against dropping one by accident.
- **A job lives as long as its handle,** whether or not anything polls it. Long-running work, such as a packet receiver, is kept alive by a handle the cart stores, and a job that starts such work returns the handle to the cart.
- **`spawn_detached` starts one without a handle,** for a job made for it. Its future gives `()`, so it has to deal with its own errors, and its closure returns something else, as `spawn_with`'s does, so it can stop once the other end is dropped. A handle can't be detached later, since that would drop its result, and leave running a job that was written to be cancelled. From inside a job, it isn't cancelled with that job. At exit, dropping the runner cancels every job there is, and no job keeps its runner alive.
- **Each job gets a `JobCtx`:**
  - `spawn` starts a sub-job, whose `SubJobHandle` is a future awaited directly, with no tick delay. Sub-jobs are cancelled with the job that holds them;
  - `spawn_with` does the same, and gives back something else that the closure returns, as `CartCtx::spawn_with` does for the cart;
  - `adopt` turns a cart handle moved into the job into a `SubJobHandle`. A cart handle can't be awaited any other way, and adopting an emptied one panics, since that's always a bug;
  - it derefs to a context of `geeb`'s, so a job reaches the cart's files with `ctx.files()`, as a callback does. The context holds them weakly, so jobs never keep the I/O thread alive, and exit still waits for queued writes.
- **Waiting on several:** `join_all` starts every sub-job, then gives the results in order. `SubJobSet` gives each as it finishes, with its key, through `next`.
- **Long jobs yield:** a job can only be paused between polls, so loaders await `yield_if_due` between steps, such as a PNG's rows. It gives way only once the poll's 2 ms slice is up, and costs a clock read otherwise. `futures-lite`'s `yield_now` always gives way.
- **Loaders return clean errors** on truncated or corrupt files, never a panic, a hang, or an allocation sized from a garbage header. They aren't hardened against malicious files, since GEEB doesn't download content.

### When a job isn't `Send`

Jobs are `'static + Send`, so the API is the same on every platform and jobs can't borrow cart or engine state. Something that isn't `Send`, held across an `.await`, stops the job from compiling:

- **An `Rc`** gives one error, "future cannot be sent between threads safely", which names the value, the `.await` it's held across, and `spawn`'s bound.
- **A `RefCell` borrow** gives two for one mistake, which name `NonNull<usize>` and `Cell<isize>`, internals the cart never wrote. The second suggests `RwLock` or `AtomicIsize`, which is the wrong fix. Both point at the binding and the `.await`.
- **The fix:** the error is about `Send`, not borrowing. End the `Rc` or the borrow before the `.await`, in a block or with `drop`. State that has to live across it goes in an `Arc`, with a `Mutex` if it changes.

## The executor

- **No async runtime.** `async-executor` natively and `async-task` directly on web, with `futures-lite` for combinators; their `unsafe` stays out of GEEB's crates ([async-task.md](../apis/async-task.md)). `geeb-core-jobs` depends on no other GEEB crate: the context jobs are given is generic there, and `geeb` fills it in.
- **Natively,** worker threads run the executor, apart from the I/O thread: `JobsSettings::workers`, at cores minus one by default. They aren't joined at exit, so a job that never yields can't hold up closing, and anything that has to survive goes through saves.
- **On web,** jobs run on the main thread, in three allowances, of which the largest left counts:
  - **three quarters of each frame,** less what the cart takes, after a `MessageChannel` message. The frame's length is the fastest tenth of the last 120, so that frames the jobs make longer don't give them more;
  - **the browser's idle time** (`requestIdleCallback`), less 1 ms, which knows of the browser's own work. It isn't enough alone, since Firefox may give none ([web.md](../notes/web.md), "Jobs and idle time");
  - **a minimum,** `JobsSettings::min_budget`, 2 ms by default, so a cart that fills its frames still loads. `CartCtx::set_job_min_budget` changes it from the current frame on, such as behind a loading screen.
- **A job woken during a drain runs in the same one,** so a chain of awaits doesn't wait a frame for each: 1000 awaited sub-jobs take one tick on every platform.
- **In a hidden tab,** where frames stop, drains take fixed slices of 10 ms, each posting the next. Loading goes on at nearly full speed, though the cart only sees results on its next tick, a second or two later.
- **Slices sit in a thread-local,** set before each poll, natively by a wrapper around every job and on web by the drain, capped at the drain's own end. One thread only ever polls one job at a time, so that's enough to keep runners apart.
- **A job's panic is fatal everywhere.** Web aborts. Natively, the panic is caught in the job and raised again on the main thread at the next callback boundary, leaving the way a panic in `tick` does; the panic hook has already logged where it happened.
- **No loop phase for jobs:** since results never show in the tick they were spawned in, nothing collects them between `tick` and `draw`.
- **On web, JS handles and futures aren't `Send`,** so they can't live inside jobs. Each runner's port and idle callback sit in a thread-local registry under a `Send` id, and each browser operation runs as a local task that answers its job through a one-shot channel, as the VFS's do.
- **Decoding stays off the I/O thread,** in jobs: a long decode there would hold up every save queued behind it.
- **Batch jobs are deferred:** splitting one job's work across cores, through rayon natively, waits until a cart needs more than a job per piece ([async-task.md](../apis/async-task.md) keeps the research).

## Saves *(B4, not built)*

- **Checkpoints write NVRAM,** which is synchronous, so a save made in a checkpoint completes before the process can be killed (Android aside). `/save/` is for everything else, saved at natural points.
- **A failed write always reaches the cart as an error,** and never destroys the last good save.
- **On web, every cart on an origin shares the `localStorage` quota,** so NVRAM is capped per cart ([web.md](../notes/web.md)).
