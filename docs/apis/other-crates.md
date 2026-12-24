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
| JPEG decoding | `zune-jpeg` 0.5 | image-rs's decoder. On web it probes JPEGs, and decodes them where the browser path is off or missing. 0.5.15 mis-decodes some valid baseline JPEGs (banded colours), fixed for 0.5.16, in release candidates only as of 2026-12-20; one project still saw misreads in rc2 on files with one scan per component. No lossless (SOF3) JPEG. One main maintainer. Checked 2026-12-20 |
| WebP decoding | `image-webp` 0.2 | image-rs's; forbids unsafe, two small dependencies. Natively for all WebP; on web only for translucent WebP, in one call (27–29 ms at 1k), since it can't stop part-way. `WebPDecoder::has_alpha` reads the header without decoding. Checked 2026-12-20 |
| JPEG XL decoding | `jxl` 0.8 (jxl-rs) | The libjxl team's decoder, used by Chrome and Firefox. BSD-3-Clause. `all-simd` natively, `simd128` on web. A push API: `process` decodes every section the input fed so far completes, so feeding less per call slices it, down to a floor of about 13 ms per call at 2k in the browsers. No colour management and no output-profile setter: it outputs the embedded encoding, or for XYB images it can't output to, sRGB (linear sRGB for float output). An optional `JxlParallelRunner` parallelises natively. Checked 2026-12-20 |
| Radiance (`.hdr`) decoding | none: GEEB's own reader | `zune-hdr` 0.5.3 decodes whole images only, to 12 bytes a pixel, and misreads valid files without an error: exponents more than 31 from 1 wrap, old-style runs are garbage, and column-ordered files are scrambled. It's also about 3× slower natively (5.7 against 1.8 ms for 1024×512), mostly from reading runs a byte at a time. Checked 2026-12-24 |
| OpenEXR decoding | `exr` 1.74 | Default features off (no rayon). The block API (`block::read`, then `all_chunks` and `sequential_decompressor`) decodes a tile or scanline group per step; GEEB interleaves the planar lines into RGBA. Checked 2026-12-20 |
| Half floats | `half` 2.7 | f16 conversion for float textures; bulk slice conversion uses F16C or NEON natively, scalar on web. In the native tree through naga, new on web. Checked 2026-12-21 |
| Pixel conversion | GEEB's own kernels | Checked 2026-12-21; none fits. `zenpixels-convert` 0.6 is closest (row plans, transfer-aware, forbids unsafe). It comes from Imazen, imageflow's one-person company, an established vendor whose crate set here is new: created 2026-03, 20 releases with breaking jumps weeks apart, a dozen dependencies mostly from the same set, and a scope of tone mapping, gamut mapping, CMS and YCbCr. Licences vary across Imazen's portfolio, so each crate in the set needs its own check. `linear-srgb` 0.7 (its sRGB part: u8 and u16 to f32 with alpha kept, forbids unsafe) shares that churn and those dependencies. `image-canvas` 0.5 (image-rs, png's maintainer) has f16 only as four channels, converts whole canvases and sees little use. `pix` 1.0 has no f16 and converts whole rasters. `colorutils-rs`, `zune-imageprocs` (pulls in zune-image) and `palette` (per colour, proc macro) don't fit. `fast-srgb8` covers only 8-bit to f32, a 256-entry table. None packs channels. `moxcms` is the established choice if ICC profiles are ever honoured |
| RNG | `oorandom`, `rand_pcg`, `fastrand` | Small, deterministic |
| Serialisation | `ron` with `serde` (used); `nanoserde`, `miniserde` | `ron` 0.12 and `serde` read input scripts, optional behind `diagnostics` (2026-12-12). GEEB-owned formats, such as saves, are still open |
| Hashing | `foldhash`, `rustc-hash` | |
| Handles | `slotmap`, `thunderdome` | Or GEEB's own |
| Collections | `arrayvec`, `smallvec` | |
| Profiling | `puffin`, `tracy-client` (⚙ **C**), `wgpu-profiler` | Feature-gated |
| WGSL includes | `naga_oil`, or a small preprocessor | |
| Base64 | `base64` 0.23 | glTF `data:` URIs |
| Dev tools | `cargo-deny`, `cargo-vet`, `cargo-auditable`, `cargo-machete`, `cargo-bloat`, `twiggy` | |
