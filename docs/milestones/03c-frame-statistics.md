# Milestone 3c: frame statistics

**Milestone 3's question:** what do real frame intervals look like on native and web, how much smoothing does `dt` need, and how should the loop treat long blocks?

**This part's subgoal:** frame statistics report the app-side frame times, from the same stamps as `dt`, so carts can show their own readout.

**Status:** not started. Split out of 3a on 2026-12-01, so 3a can close on its measurements. What's left is in the root [todo.md](../../todo.md), the findings in [03-claude.md](03-claude.md), and the decisions in [03-decisions.md](03-decisions.md). `dt` stays raw (`03-decisions.md`, D4); the statistics only report.

**Builds on:** 1, 2, 3a (the tick stamps, D10, and the timing cart's logs, D9, to check against).

**Dependencies:** none new. The histogram is written in-house rather than taking the `hdrhistogram` crate.

Milestone 3 closes with this part.

## Done when

- **Frame statistics** *(moved from `later-decisions.md` D17 into 3a, then into 3c, 2026-12-01)*: engine code, not behind `diagnostics`, so carts can show their own readout. They report, and don't touch the loop or `dt`.
  - **App-side frame times** (2026-12-01): acquire to acquire on native, like PresentMon's interval between presents, which most benchmark tools build their lows on. No CPU-side point can see the display's spacing: where frames queue (XWayland, Windows), catch-up bursts render back to back and show as short frames, while the display spaces them a refresh apart. So during bursts the fps and the short end of the distribution are noisier than what's on screen; long frames, and so the lows, are long on both sides. The acquire is still the best CPU point, since a blocking acquire returns on a vsync and a Wayland frame callback is the compositor's clock; present-to-present would add each frame's work jitter. On web the timeline follows refreshes, so there the numbers are already display-side. A display-side series on native waits for present timing (`later-decisions.md` D18).
  - **What's counted:** the interval between frames, from the same stamps as `dt` (post-acquire on native, the document timeline on web). Every run that presents is a frame, draw-only runs included: they put an image on screen, and they're stamped like any other redraw. Fallback ticks aren't frames. *(Rule revised 2026-12-01.)*
  - **Idle stretches are skipped:** an interval that contains a fallback tick isn't counted if that tick came at least half of `max_dt` after the previous frame's present returned. The loop then sat idle waiting for a redraw (minimised on Wayland, a hidden tab, no surface). The fallback deadline counts from the start of the last run, so after a hitch it has already passed, or nearly, when the slow frame presents: its fallback tick follows within a few milliseconds, and the long interval counts. Both times are compared in real time (`Instant`s, as in `FrameTiming`), not on the timeline. The first present after a skipped interval starts the next one, so a hidden stretch's length never reaches the statistics.
  - **Misclassified, and accepted:** a hidden stretch that starts straight after a frame longer than half of `max_dt` counts as one long frame, and a compositor stall over `max_dt` while the window is visible is skipped (none has been seen outside Alt-Tab). Neither matters much: anyone reading the statistics has the window open and focused *(her point, 2026-12-01)*.
  - Frames rendered while the window is covered count, since they're real presents. Under gamescope that includes frames it never shows (about 720 presents a second at 90 Hz), as an application-side count in PresentMon would. Real stutter counts, including the first frame's pipeline build: catching it is what the lows are for.
  - **Readout:** fps and mean frame time over about the last second, as elapsed time over frame count (never an average of 1/`dt`, which is biased upwards), updated about 4 times a second.
  - **Lows, as percentiles:** the 1% and 0.1% lows are the 99th and 99.9th percentile frame times, also given as fps, plus the worst frame. Each is `None` until its window holds enough frames, at least 1/q (1,000 for the 0.1% low, about 17 s at 60 Hz).
  - **Storage:** log-bucketed histograms, as in HdrHistogram: 64 sub-buckets per power of two of microseconds (about 1.1% relative error), indexed from the value's bits, about 1,000 `u32` counters (4 KB) each. Inserting is O(1), and neither memory nor readout cost depends on the frame rate or the window's length.
  - **Windows:** a rolling window from two histograms that swap every 60 s, read as their union (between 1 and 2 minutes of frames; a hitch stays in the lows that long), and a session histogram the cart can reset, at the start of a benchmark segment, say.
- **Checked:** on the timing cart, the statistics agree with the logged intervals to within the bucket error. *(2026-12-01.)*
