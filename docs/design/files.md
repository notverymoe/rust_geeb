# Files, jobs and saves

**Status:** not built: the VFS in B3, load jobs in B4, saves in B5. These are the constraints going in; those milestones decide the API.

## Load jobs

- **Loading is async Rust, and only jobs await.** The cart's callbacks stay synchronous, so the async surface stays small.
- **A job returns whatever the cart wants,** from one image to a whole level. Dependencies, such as a glTF's buffers, are just more awaits, and loaders produce CPU data only. Carts upload it in any callback.
- **Never wait for a job inside a callback.** On native it only stalls the frame; on web it hangs the page, because the job can't progress while the frame runs. GEEB can't detect this, so the docs carry it.
- **Jobs are `'static + Send`,** so the API is the same on every platform and jobs can't borrow cart or engine state. The cost: an `Rc` or `RefCell` borrow held across an await makes a job non-`Send`, and the error points at the await. The docs need a section on that.
- **Dropping a job cancels it.**
- **Results appear whenever they're ready:** at any time on native, between frames on web. There's no latching at frame boundaries, because a job can share state through its own channels, which GEEB can't latch.
- **No caching by path;** carts cache if they want.
- **Loaders return clean errors** on truncated or corrupt files, never a panic, a hang, or an allocation sized from a garbage header. They aren't hardened against malicious files, since GEEB doesn't download content.

## The executor

- **No async runtime,** and no `unsafe`: wakers from `std::task::Wake` on an `Arc` keep `forbid(unsafe_code)`.
- **Two drivers behind one API:** a small worker pool on native, and polling between frames, within a time budget, on web.
- **On web, JS futures aren't `Send`,** so they can't live inside jobs; each fetch runs as a local task that wakes its job.
- **On web every decode is a main-thread hitch,** so carts planning a web release load up front, in a boot set and behind loading screens.
- **Native asset paths** resolve relative to the executable, not the working directory.

## The VFS and saves

- **Two roots:** `/data/` (read-only) and `/save/`. On web they're fetch and `localStorage`.
- **The save directory** is the per-user data directory, found by hand (no `directories` crate). Not finding it is a startup error.
- **Saves are synchronous,** so a save made in a checkpoint completes before the process can be killed (Android aside).
- **Saves are atomic:** a failed write never destroys the last good save, and always reaches the cart as an error.
- **On web, every cart on an origin shares the `localStorage` quota,** so GEEB caps each cart ([web.md](../notes/web.md)).
- **A case-mismatch diagnostic** catches paths that only work on case-insensitive filesystems.
- **Later:** mod overlays over `/data/`, native only.
