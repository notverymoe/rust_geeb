# Carts after the milestones

Small real programs, built on the GEEB API, that decide what GEEB needs next. Each cart is its own crate under `carts/`, depending on `geeb` like a game would, and runs with `cargo run -p <cart>` (or `scripts/web/serve.sh <cart>`). Larger test games will be decided later.

## Diagnostic carts

Kept around as tools.

- **Gamepad tester** (after milestone 1): every virtual pad input live, with press counts, trigger hysteresis, deadzones before and after, and pads connecting and disconnecting.
  - It exercises the whole input path, is where the keyboard map gets tried by feel, and is where the brief's open question 1 (device-to-player assignment) gets settled.
  - It runs on native and on web, in Firefox and Chrome, which is where gilrs's web backend gets checked: Firefox only exposes a pad after a button press while the page is visible, and button mappings and triggers there are otherwise untested.
  - It's also where I check whether gilrs applies its own deadzone. Porting it to Android is part of the later Android input work.
- **Pixel diorama** (after milestone 9): a static pixel-art scene with overlapping semi-transparent sprites and a glowing sun. It checks integer scaling, the framebuffer's sizing modes (`later-decisions.md`, D14) and the bilinear fallback while resizing, and draws values above 1.0 for HDR. A candidate for golden-image tests later.
- **Save toy** (alongside milestone 7): an idle counter that saves on `Checkpoint`, used to try to break saving: closing the window, `kill -9`, closing the tab, backgrounding a phone browser. It tests lifecycle and atomic saves end to end.
- **Load thrasher** (after milestone 9): loading is the expected design pain point, so this cart hammers load jobs.
  - Many jobs in flight at once, the same path read repeatedly (no caching), jobs dropped mid-load, nested loaders, missing, truncated and corrupt files, and very large images.
  - It watches frame times for hitches (especially on web, where decoding happens on the main thread), error reporting, cancellation, and memory (process resident size is enough at first).
  - Its web measurements feed the loading guidance, and it grows as loading does: KTX2 and Basis, then glTF with mesh normalisation.

## Small test carts

- **Breakout** (after milestones 1, 3 and 7; sound effects after milestone 10): a fast ball against thin bricks tests the `dt` clamp directly (does the ball tunnel at the maximum `dt`?), swept collision, and particles for the sprite batcher, plus sound effects.
- **Rhythm tapper** (after milestone 10): hitting a button on the beat is the harshest test of audio-visual sync: Kira's clock against frame time, input latency, and whether web timing (Firefox's 1 ms timer) is good enough.
- **PS1 corridor flythrough, with audio** (after Breakout and milestone 10): a camera moving down a textured corridor, with no gameplay. It covers the depth target, the unlit and vertex-coloured shaders, and custom WGSL for affine warping, vertex snapping and fog (`../notes/retro-rendering.md`, which also has Unreal's texture dither as an optional extra). Audio rides along: spatial emitters placed down the corridor (dripping, hum) for panning and distance falloff, a music bed, and a toggle that tweens a muffled low-pass bus.
- **Lit scene** (when the tonemappers are evaluated): a small 3D scene lit beyond SDR, with bright highlights and saturated lights, to try the tonemap candidates on GEEB's content and HDR setup (`later-decisions.md`, D16), along with eye adaptation. The first cart with real lighting; the PS1 corridor stays unlit. *(Split from the corridor, 2026-12-01.)*
