# Other useful crates

**Checked:** 2026-11-21, but versions weren't re-checked. Check crates.io and run `cargo deny` before adopting anything. There's no detail file; this is the whole note.

Markers: ⚙ build script, **C** C or C++ dependency.

| Need | Pick | Notes |
|---|---|---|
| GPU POD casting | `bytemuck` | The derive is an optional proc macro. `encase` for std140/std430 layouts |
| Atlas packing | `etagere` | Pure Rust, small; used offline |
| Tangents | `mikktspace` or `bevy_mikktspace` | Undecided (later decisions, D8). `bevy_mikktspace` 1.0.0 needs Rust 1.85.1, and docs.rs failed to build it, so read the source |
| Mesh optimisation | `meshopt` (⚙ **C**) | Use gltfpack offline instead |
| 2D tessellation | `lyon` | Large; only if vector shapes are needed |
| Logging | `console_log`/`wasm-logger` on web, `android_logger` on Android | GEEB installs its own logger |
| Async | `async-task`, `futures-lite`, `pollster`, `wasm-bindgen-futures` (matching the wasm-bindgen pin) | Fits GEEB's small executor. `pollster` is pinned `=1.0.1` (in use); relax to `"1.0"` once 1.0.2 (2026-11-17) has aged |
| Zstd | `ruzstd` | Pure Rust; needed for KTX2 |
| RNG | `oorandom`, `rand_pcg` or `fastrand` | Small and deterministic |
| Small serialisation | `nanoserde` or `miniserde` | For GEEB-owned formats (font atlases, bindings) |
| Hashing | `foldhash`, `rustc-hash`, `hashbrown` | `foldhash` comes with parry anyway |
| Generational handles | `slotmap`, `thunderdome` | Or keep GEEB's own |
| Inline collections | `arrayvec`, `smallvec` | |
| Profiling | `puffin`, `tracy-client` (⚙ **C**), `wgpu-profiler` | Feature-gate all of them |
| WGSL preprocessing | `naga_oil`, or a simple `#include` preprocessor | |
| Base64 (glTF `data:` URIs) | `base64` 0.23 | |
| Supply chain and size (dev tools) | `cargo-deny`, `cargo-vet`, `cargo-auditable`, `cargo-machete`, `cargo-bloat`, `twiggy` | |

**The ones that fit the design now:** `bytemuck`, `etagere` (in an xtask), `ruzstd` (with KTX2), and a small serialisation crate for GEEB's own formats.
