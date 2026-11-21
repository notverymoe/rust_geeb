# Milestone 7: decisions

Decisions not yet recorded in the brief or the plan. Outcomes only; delete an entry once it's recorded elsewhere. Numbers are never reused.

## Added from other milestones

From milestone 1, 2026-11-25:

- **D2. Cancelling a close is decided here.** Her preferences:
  - **An owned token:** `CartEvent::CloseRequested(CloseRequest)`, wrapping `Rc<Cell<bool>>`. `CartEvent` stays lifetime-free and `Clone`, and carts can forward events. The cost is one allocation per close request. A token cancelled after its callback does nothing; GEEB can log a warning, since the runtime's clone is gone by then (a strong count of 1).
  - **A dedicated method:** `close_requested(&mut self, ctx) -> CloseResponse`, defaulting to `Close`. It's checked at compile time with no allocation, but it's a second method a wrapper cart has to forward. Use an enum, not a `bool`.
  - **Rejected:** a borrowed `&'a CloseRequest`, which would put a lifetime on `CartEvent`. None of eleven comparable engines (LÖVE, PICO-8, Picotron, Macroquad, ggez, MonoGame, raylib, pygame, DragonRuby, SDL3, libGDX) needs a lifetime on an event.

Next number: D5. D1, D3 and D4 (`CartCtx` serving `event`, the second-report check, the `localStorage` cap) are in the plan, 2026-11-25.
