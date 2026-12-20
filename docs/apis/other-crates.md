# Other useful crates

**Checked:** 2026-11-21; versions not re-checked. Run `cargo deny` before adopting any. ⚙ means a build script, **C** a C or C++ dependency.

| Need | Pick | Notes |
|---|---|---|
| POD casting | `bytemuck` | The derive is an optional proc macro; `encase` for std140/std430 |
| Atlas packing | `etagere` | Offline, in an xtask |
| Tangents | `mikktspace` or `bevy_mikktspace` | Undecided |
| Mesh optimisation | gltfpack, offline | Not `meshopt` (⚙ **C**) |
| Logging | `console_log` (web), `android_logger` | GEEB installs its own |
| Async | `futures-lite`, `pollster` (`1.0`, locked at 1.0.2), `wasm-bindgen-futures` | Jobs run on `async-executor`, with `futures-lite` for combinators ([async-task.md](async-task.md)) |
| Data parallelism | `rayon` | Native batch jobs, deferred from B3; checked 2026-12-15 in [async-task.md](async-task.md) |
| Zstd | `ruzstd` | For KTX2 |
| JPEG decoding | `zune-jpeg` 0.5 | image-rs's decoder, natively only: the browser decodes JPEG on web. 0.5.15 mis-decodes some valid baseline JPEGs (banded colours), fixed for 0.5.16, in release candidates only as of 2026-12-20; one project still saw misreads in rc2 on files with one scan per component. No lossless (SOF3) JPEG. One main maintainer. Checked 2026-12-20 |
| WebP decoding | `image-webp` 0.2 | image-rs's; forbids unsafe, two small dependencies. Natively for all WebP; on web only for translucent WebP, in one call (27–29 ms at 1k), since it can't stop part-way. `WebPDecoder::has_alpha` reads the header without decoding. Checked 2026-12-20 |
| JPEG XL decoding | `jxl` 0.8 (jxl-rs) | The libjxl team's decoder, used by Chrome and Firefox. BSD-3-Clause. `all-simd` natively, `simd128` on web. A push API: `process` decodes every section the input fed so far completes, so feeding less per call slices it, down to a floor of about 13 ms per call at 2k in the browsers. No colour management and no output-profile setter: it outputs the embedded encoding, or for XYB images it can't output to, sRGB (linear sRGB for float output). An optional `JxlParallelRunner` parallelises natively. Checked 2026-12-20 |
| OpenEXR decoding | `exr` 1.74 | Default features off (no rayon). The block API (`block::read`, then `all_chunks` and `sequential_decompressor`) decodes a tile or scanline group per step; GEEB interleaves the planar lines into RGBA. Checked 2026-12-20 |
| RNG | `oorandom`, `rand_pcg`, `fastrand` | Small, deterministic |
| Serialisation | `ron` with `serde` (used); `nanoserde`, `miniserde` | `ron` 0.12 and `serde` read input scripts, optional behind `diagnostics` (2026-12-12). GEEB-owned formats, such as saves, are still open |
| Hashing | `foldhash`, `rustc-hash` | |
| Handles | `slotmap`, `thunderdome` | Or GEEB's own |
| Collections | `arrayvec`, `smallvec` | |
| Profiling | `puffin`, `tracy-client` (⚙ **C**), `wgpu-profiler` | Feature-gated |
| WGSL includes | `naga_oil`, or a small preprocessor | |
| Base64 | `base64` 0.23 | glTF `data:` URIs |
| Dev tools | `cargo-deny`, `cargo-vet`, `cargo-auditable`, `cargo-machete`, `cargo-bloat`, `twiggy` | |
