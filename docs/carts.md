# Carts

Each cart is its own crate under `carts/`, depending on `geeb` as a game would. Run one with `cargo run -p <cart>`, or `scripts/web/serve.sh <cart>`.

## Built

- **`diagnostics`:** a pass/fail script of fault-injection steps (surface loss, simulated acquire results, startup delays) through `geeb`'s `diagnostics` feature, then a soak.
- **`timing`:** runs freely, moves a square in whole pixels, stalls on purpose (single slow frames, spread slowdowns, a CPU-bound mode), and dumps each redraw's timing for replay. Its summary also checks `PerfMon`'s average against a replay of the logged frames.

Claude maintains these and the planned diagnostic carts below. [Blackout](target.md), the target, is the maintainer's.

## Planned

- **Gamepad tester** (B1): every pad input live, with press counts, trigger hysteresis, and deadzones before and after, as pads connect and disconnect, on native and in both browsers. It's where the keyboard map gets tried by feel, where gilrs's web backend and deadzone get checked, and where device-to-player assignment gets settled.
- **Save toy** (B5): an idle counter that saves on `Checkpoint`, used to try to break saving: window close, `kill -9`, closing the tab, a backgrounded phone browser.
- **Load thrasher** (B4): many jobs at once, the same path read repeatedly, jobs dropped mid-load, nested loaders, missing, truncated and corrupt files, and very large images, while watching frame times (especially on web), errors, cancellation and memory.
