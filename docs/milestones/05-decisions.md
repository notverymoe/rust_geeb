# Milestone 5: decisions

Decisions not yet recorded in the brief or the plan. Outcomes only; delete an entry once it's recorded elsewhere. Numbers are never reused.

Open: D4. Next number: D5.

D1–D3 (why this milestone exists, what moved here, the `device.poll` guard) are in the plan, 2026-11-25.

## D4: when the DOM error hook shows (open; from milestone 1, 2026-11-25)

Does the default DOM element show GEEB's message only when the cart supplies no `CartReport`, or always, alongside the cart's report?

- **Always:** a cart whose report only logs to a file still shows the player something, rather than a black page. The cost is that a cart wanting its own styled error page has to remove GEEB's element, or needs an opt-out (which could wait for `later-decisions.md`).
- **Only without a `CartReport`:** carts own the page completely, but a report that doesn't touch the page leaves the player with a frozen canvas.

The docs disagree on this, and both should match once it's settled: `CLAUDE.md` ("on web GEEB also shows it in the page") reads as "always", while the brief's "Fatal errors" calls it still open.
