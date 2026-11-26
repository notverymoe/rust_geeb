# Milestone 1: decisions

Decisions not yet recorded in `CLAUDE.md`, the brief or the plan. Outcomes only; delete an entry once it's recorded elsewhere. Numbers are never reused.

Next number: D25.

D23 (`Cart::frame` renamed `draw`, to match the `undrawn_tick` terminology and `tick`'s length, and to avoid clashing with `geeb_wgpu::Frame`) was recorded in `CLAUDE.md` and the brief on 2026-11-25.

D22 and D24 were recorded on 2026-11-26. The reasoning the brief doesn't keep:

- **D22** came from tier 0's soak on KWin, where a restore's draw-only run was followed by the fallback tick 0.4 ms later. Under the old rule (due `max_dt` after the last tick), any draw-only run landing late in the tick interval was followed by a fallback tick within one refresh. A restore can now lose up to one refresh of game time to the `max_dt` clamp.
- **D24** replaced a 1 ms floor on `dt`, which added game time whenever the measured interval was below 1 ms: runs above 1 kHz, back-to-back runs from simulated acquire failures, and above all a coarse clock, where most runs read 0. Rejected: throttling frames to 1 kHz (it blocks the loop or fights Fifo, and holds back real frames under a coarse clock); a lower floor of 0.1 or 0.01 ms (it still creates time, and makes `1/dt` spikes larger); and a residual paying the floor back (it misses sustained ticks above 1 kHz, and overlaps milestone 3's smoothing residual). Under a coarse clock, a coalesced run's repeated frame is about as stuttery as the floor was; milestone 3's snapping is the real fix there.

D1–D24 are now recorded. Older references to them (in the retired `01-claude.md`, now only in git history, say) resolve here:

| Entries | Topic | Now in |
|---|---|---|
| D1–D3 | `tick` and `frame`, background ticks, `frame` renders from state | Brief, "Ticks and frames" |
| D4 | `Cart::prepare` and `geeb_main!` | Brief, "Main loop" |
| D5 | `CartReport`, the DOM element, fatal-on-first | Brief, "Fatal errors" |
| D6 | One `CartCtx` | Brief, "The cart context"; the encoder question is open question 2 |
| D7 | Submits after callbacks | Brief, "Ticks and frames" |
| D8 | `CartEvent` by value, `CartState::NotReady` | Brief, "Events" and "Main loop" |
| D9, D10 | `Validation` is fatal; `Destroyed` is swallowed | Brief, "GEEB draws last" |
| D11 | `geeb_wgpu`, the present pass in `geeb` | Brief, "Crate boundaries" |
| D12 | `geeb::time`, `max_dt`, `MIN_DT` | Brief, "`dt` bounds and smoothing" |
| D13, D14 | The 8-bit sRGB surface; the native window | Brief, "Rendering and presentation" |
| D15 | The `diagnostics` feature | Brief, "Milestone plan" |
| D16 | Device loss as milestone 5, and the renumbering | Brief, "Milestone plan" |
| D17 | The amended no-WebGPU criterion | `05-device-loss.md` (moved there with the DOM hook, 2026-11-25) |
| D18 | The scope test | Brief, "Milestone plan" |
| D19, D20 | No SPDX headers; the inline-tests rule | `CLAUDE.md` |
| D21 | Decisions kept per milestone | `index.md` |
| D22 | The fallback tick counts from the last run; game time runs slow below `1 / max_dt` | Brief, "Ticks and frames" and "`dt` bounds and smoothing" |
| D23 | `Cart::frame` renamed `draw` | `CLAUDE.md` and the brief |
| D24 | Ticks at least `min_dt` apart, configurable, replacing `MIN_DT` | Brief, the same two sections; `CLAUDE.md`, "The cart" |

Work milestone 1 handed over is in the receiving milestones' plans, marked "from milestone 1", or in `later-decisions.md`.
