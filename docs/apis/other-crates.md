# Other useful crates

**Checked:** 2026-11-21; versions not re-checked. Run `cargo deny` before adopting any. ⚙ means a build script, **C** a C or C++ dependency.

| Need | Pick | Notes |
|---|---|---|
| POD casting | `bytemuck` | The derive is an optional proc macro; `encase` for std140/std430 |
| Atlas packing | `etagere` | Offline, in an xtask |
| Tangents | `mikktspace` or `bevy_mikktspace` | Undecided |
| Mesh optimisation | gltfpack, offline | Not `meshopt` (⚙ **C**) |
| Logging | `console_log` (web), `android_logger` | GEEB installs its own |
| Async | `async-task`, `futures-lite`, `pollster` (`1.0`, locked at 1.0.2), `wasm-bindgen-futures` | Fits the small executor |
| Zstd | `ruzstd` | For KTX2 |
| RNG | `oorandom`, `rand_pcg`, `fastrand` | Small, deterministic |
| Serialisation | `ron` with `serde` (used); `nanoserde`, `miniserde` | `ron` 0.12 and `serde` read input scripts, optional behind `diagnostics` (2026-12-12). GEEB-owned formats, such as saves, are still open |
| Hashing | `foldhash`, `rustc-hash` | |
| Handles | `slotmap`, `thunderdome` | Or GEEB's own |
| Collections | `arrayvec`, `smallvec` | |
| Profiling | `puffin`, `tracy-client` (⚙ **C**), `wgpu-profiler` | Feature-gated |
| WGSL includes | `naga_oil`, or a small preprocessor | |
| Base64 | `base64` 0.23 | glTF `data:` URIs |
| Dev tools | `cargo-deny`, `cargo-vet`, `cargo-auditable`, `cargo-machete`, `cargo-bloat`, `twiggy` | |
