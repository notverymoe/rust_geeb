# Files, jobs and saves

**Status:** the VFS and NVRAM are built (B2), in `geeb-core-files`, reached through `CartCtx::files` with the types in `geeb::files`. Load jobs and the executor are built (B3), in `geeb-core-jobs`, reached through `CartCtx::spawn` with the types in `geeb::jobs`; until B3 closes, the detail of what was built is in [b3-decisions.md](../milestones/b3-decisions.md). Checkpoints and the lifecycle around saves come in B4, and their section is the constraints going in. The code has the exact signatures.

## The VFS

- **One namespace:** `/data/` (read-only) and `/save/` are mounts in one tree, and the leading `/` is optional. Paths are `relative-path`'s, re-exported as `geeb::files::path` (`Path`, `PathBuf` and the rest). Making a path never fails, as in std; the read or write checks it: normalised, the first component names the mount, `..` can't climb above the root, and no component holds `\` or `:`, which Windows reads as a separator, a drive or a stream.
- **Exact case natively; on web, whatever the storage does.** Natively, each read and write walks the path's components against the directory entries, so a path that only works on a case-insensitive filesystem fails on every one. A mismatch is `NotFound` with the path as it exists as a hint, and a write is refused rather than making a second file that differs in case.
- **On web nothing checks case.** OPFS is case-sensitive in Firefox and Chrome but follows the host's filesystem in WebKit ([web.md](../notes/web.md)), and `/data/` is whatever the server does. `/data/` is the same folder natively, so a native run catches a wrong-case path before it reaches a web host; `/save/` paths are the cart's own. A check is possible for OPFS, by listing each directory on the way, but only matters in WebKit; one for `/data/` would need a manifest of its names built by the scripts, since HTTP lists no directories.
- **Reads and writes are futures:** `read_bytes`, `read_string` and `write_bytes`, which takes anything that becomes bytes. Each future owns what it needs (`Send + 'static`), so it can outlive the callback and move into a job. A path error is found when the future is made and comes out of its first poll, with no I/O. Carts await them in jobs, whose context lends the files; `geeb` polls its own captures each tick with `poll_once`, which isn't public. Natively a cart may block on one, on web never.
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
- **On web,** `/data/` is fetched from `data/` beside the page, or under a remote base (`DirBaseWeb`), with each component URL-encoded; `/save/` is OPFS, in the cart's own directory. `scripts/web/serve.sh` links the cart's `data/` beside the page, and `scripts/package.sh` copies it into both builds.
- **Captures** go through the files too, outside the VFS: natively into the capture directory, numbered on the I/O thread; on web as a download ([loop.md](loop.md), "Frame capture").

## Load jobs

- **Loading is async Rust, and only jobs await.** The cart's callbacks stay synchronous, so the async surface stays small.
- **A job returns whatever the cart wants,** from one image to a whole level. Dependencies, such as a glTF's buffers, are just more awaits, concurrent ones through `join_all`, and loaders produce CPU data only. Carts upload it in any callback.
- **Never wait for a job inside a callback.** On web it hangs the page, because the job can't progress while the frame runs. Because of the delay below, waiting on a job spawned in the same tick hangs natively too. In debug builds, a cart handle polled past a threshold within one tick warns once that it's being waited on in a loop.
- **Jobs are `'static + Send`,** so the API is the same on every platform and jobs can't borrow cart or engine state. The cost: an `Rc` or `RefCell` borrow held across an await makes a job non-`Send`, and the error points at the await. The docs need a section on that.
- **Pull, not push:** `spawn` returns a typed cart handle that the cart polls. Taking the result empties the handle, so it can sit in a field and still hand its result over once. A set hands back many results as they finish.
- **Results show from the tick after the spawn.** A cart handle records the tick it was spawned in and hides a finished result until a later tick, so no platform gives same-tick results. Ticks come from `CartCtx` as a `Tick`: `Copy`, ordered, and constructible only by GEEB, so a stale one can only delay a result. Fallback ticks count; redraws that only draw don't. Later results still land whenever they finish, mid-tick included natively; the delay is there to stop busy loops, not to make the platforms identical.
- **Each job gets a `JobCtx`,** which spawns jobs whose tasks are awaited directly, with no tick delay or poll tracking; `join_all` is spawning each and awaiting them in turn. It also turns a cart handle moved into the job into such a task, so a job can await one the cart spawned. Only a `JobCtx` can, so a cart handle has no awaitable form in the cart's callbacks. Turning a handle whose result was already taken panics, since that's always a bug.
- **Dropping a handle cancels its job,** so cancellation follows ownership: a cancelled job drops the handles it holds. Handles are `#[must_use]`, against dropping one by accident.
- **A job's own channels aren't delayed:** a cart that wants push sends from its jobs into its own channel and gets results as they come.
- **Loaders return clean errors** on truncated or corrupt files, never a panic, a hang, or an allocation sized from a garbage header. They aren't hardened against malicious files, since GEEB doesn't download content.

## The executor

- **No async runtime.** `async-executor` natively and `async-task` directly on web, with `futures-lite` for combinators; their `unsafe` stays out of GEEB's crates ([async-task.md](../apis/async-task.md)).
- **Two drivers behind one API:**
  - **Natively,** worker threads at cores minus one each run the executor, apart from the I/O thread. They aren't joined at exit, so a job that never yields can't hold up closing.
  - **On web,** jobs run on the main thread in the browser's idle time (`requestIdleCallback`), and a job woken during a drain runs in the same one, so a chain of awaits doesn't wait a frame for each. When there's no idle time, a `MessageChannel` message still gives them a minimum each frame. In a hidden tab, where frames stop, the drain paces itself by the wall clock, so loading goes on.
- **A job's panic is fatal everywhere.** Web aborts. Natively, the panic is caught in the job and raised again on the main thread at the next callback boundary, leaving the way a panic in `tick` does; the panic hook has already logged where it happened.
- **No loop phase for jobs:** since results never show in the tick they were spawned in, nothing collects them between `tick` and `draw`.
- **Long jobs yield:** the budget can only be checked between polls, so loaders await `yield_if_due` between steps, such as a PNG's row chunks; it gives way once the poll's 2 ms slice is up.
- **Batch jobs are deferred:** splitting one job's work across cores, through rayon natively, waits until a cart needs more than a job per piece ([async-task.md](../apis/async-task.md) keeps the research).
- **On web, JS futures aren't `Send`,** so they can't live inside jobs; each browser operation runs as a local task that answers its job through a one-shot channel, as the VFS already does.
- **Decoding stays off the I/O thread,** in jobs: a long decode there would hold up every save queued behind it.
- **On web, most decodes don't hitch:** opaque images decode off the main thread in the browser, and the Rust decoders run between frames in slices. What can't be sliced still stalls a frame, such as translucent WebP and large KTX2 levels, so carts planning a web release load those up front, in a boot set or behind loading screens.

## Saves *(B4, not built)*

- **Checkpoints write NVRAM,** which is synchronous, so a save made in a checkpoint completes before the process can be killed (Android aside). `/save/` is for everything else, saved at natural points.
- **A failed write always reaches the cart as an error,** and never destroys the last good save.
- **On web, every cart on an origin shares the `localStorage` quota,** so NVRAM is capped per cart ([web.md](../notes/web.md)).
