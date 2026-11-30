# Milestone 7: lifecycle events

**Question:** can each platform, Android included, produce the checkpoint, close and exit semantics, in order?

**Status:** not started.

**Builds on:** 1, 6.

**Dependencies:** none new. Research input: `../notes/web.md` ("Saves") and `../notes/android.md`.

`CartEvent` gets its variants here, and with them `Cart::event` delivery through `CartCtx`. Milestone 2's `FramebufferReconfigured` was deferred with the framebuffer's sizing modes (`later-decisions.md`, D14, 2026-11-27). Event callbacks are submitted like every other callback, and the events delivered together may share one submit.

## Done when

- **Cancelling a close is decided** before building it: an owned token or a dedicated method (`07-decisions.md`, D2).
- On desktop, closing the window produces `CloseRequested`, which can be cancelled; if it isn't, `Checkpoint(Exiting)` then `Exiting(WindowClosed)` follow, in logged order.
- On web, hiding the page and `pagehide` produce checkpoints, in Firefox and Chrome. Test a tab switch, a tab close, and backgrounding a mobile browser if a phone is to hand. A `localStorage` write made in the checkpoint survives.
- A web save over GEEB's cap fails with a clean error. The cap is settled here, and the cart docs state it, noting that every cart served from one origin shares the `localStorage` quota. *(From milestone 1, 2026-11-25.)*
- On Android, backgrounding produces `Checkpoint(Suspending)` then `Suspended`, and resuming produces `Resumed` with a new surface. A save made in the checkpoint survives the process being killed while backgrounded (`adb shell am kill`). System Back produces `CloseRequested`.
- An atomic save is never left corrupted when the process is killed mid-write (`kill -9` in a loop).
- After a fatal validation error, the cart's GPU work in `Checkpoint` and `Exiting` raises no second report. The device is still alive then, so that work can raise more errors, and the uncaptured handler ignores them once a fatal error has been reported (fixed in milestone 1). *(From milestone 1, 2026-11-25.)*
