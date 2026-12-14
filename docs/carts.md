# Carts

Each cart is its own crate under `carts/`, depending on `geeb` as a game would. Run one with `cargo run -p <cart>`, or `scripts/web/serve.sh <cart>`.

## Built

- **`diagnostics`:** a pass/fail script of fault-injection steps (surface loss, simulated acquire results, startup delays) through `geeb`'s `diagnostics` feature, then a soak.
- **`idle`:** a blank window that clears each frame and does nothing else, in a window rather than fullscreen, for watching what GEEB logs on its own.
- **`shadows`:** stencil shadow volumes for convex brushes (Z-up, TrenchBroom-style plane sets), with a fly camera, the scene's viewpoints to jump between, a moving light that rebuilds every brush's volume each tick as a stress test, lightning through a barred window for thin casters, a door and a lift that rebuild their own volumes as they move, flush slabs with a light in their seam, debug views of the volumes and the stencil count, a cycle of framebuffer sizings, and scripted capture of viewpoints to PNG through GEEB's frame capture, natively, for comparing against the headless example. `SHADOWS_SCENE=mall` swaps in a mall of 50 lamps and about 690 brushes, here and in `shadows_hybrid`. Both wear a normal-mapped carpet texture, built in. Its [README](../carts/shadows/README.md) covers the algorithm and controls, and its [guide](../carts/shadows/guide.md) teaches shadow volumes from it.
- **`shadows_hybrid`:** the design the shadow-volume experiments point to ([notes](notes/shadow-volumes.md)): still brushes' volumes for still lights built once on the CPU, clipped and kept; everything that moves extruded on the GPU each frame; deferred, single-lit shading, the lights adding up in a 4-byte BT.2020 target where the device allows. Its [README](../carts/shadows_hybrid/README.md) covers how the parts fit and what it measured.
- **`tester`:** the gamepad tester's first version. It logs every change in player 0's controller each tick (presses and releases with their counts, and analog values once they move by 0.05, or reach rest or full) and every change in the game's focus. It runs windowed. With `geeb/diagnostics` on, an input script drives it unattended ([loop.md](design/loop.md), "Scripted runs").
- **`timing`:** runs freely, moves a square in whole pixels, stalls on purpose (single slow frames, spread slowdowns, a CPU-bound mode), and dumps each redraw's timing for replay. Its summary also checks `PerfMon`'s average against a replay of the logged frames.

Each passes `geeb_main!` an identity with `geeb-<cart>` as its application, since on Linux the application alone names its save folder ([files.md](design/files.md)). None has a `data/` folder yet.

Claude maintains these and the planned carts below. [Blackout](target.md), the target, is the maintainer's.

## Planned

- **Gamepad tester** (after GEEB's MVP, [gamepad-tester.md](features/gamepad-tester.md)): `tester` grown into a live view of every input, with press counts, trigger hysteresis, deadzones before and after, and stick directions, as pads connect and disconnect, on native and in both browsers. It's where per-pad behaviour gets checked, and where device-to-player assignment gets tried.
- **Save toy** (B4): an idle counter that saves on `Checkpoint`, used to try to break saving: window close, `kill -9`, closing the tab, a backgrounded phone browser.
- **Load thrasher** (B3): many jobs at once, the same path read repeatedly, jobs dropped mid-load, nested loaders, missing, truncated and corrupt files, and very large images, while watching frame times (especially on web), errors, cancellation and memory.
