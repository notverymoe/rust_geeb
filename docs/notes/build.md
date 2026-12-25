# Build

**Checked:** 2026-11-21. Measure, don't assume.

## Size in CI

- **Aim and ceiling** (2026-12-06): keep the engine small, but the ceiling is load time, not a byte count. The engine taking a few seconds to load on a decent connection is acceptable, which puts the ceiling around 50 MiB. **The first threshold is 20 MiB** in CI's raw figure; crossing it means measuring real load times in both browsers before going further.
- **CI's `wasm` job reports each cart's size** in its summary, raw and gzipped. These are the modules before `wasm-bindgen` and `wasm-opt`, so they track the trend, not the shipped size.
- **Baseline (2026-12-02):** about 2.0 MiB raw and 490 KiB gzipped per cart, with the `diagnostics` feature on.
- **CI builds with `--all-features`,** so every cart carries `capture`'s PNG encoder, about 60 KiB gzipped, though only carts that capture turn it on. A cart without it is that much smaller than CI reports.
- **At B1's close (2026-12-13):** about 2.2 MiB raw and 591–611 KiB gzipped per cart (`shadows` 641 KiB). Input, the debug tooling and winit's changes added about 55 KiB over B0, and capture the 60 KiB above.
- **At B2's close (2026-12-14):** about 2.3–2.4 MiB raw and 604–636 KiB gzipped per cart. The files, `web-sys`'s OPFS features included, added about 13 KiB gzipped, and `diagnostics` its files exercise. `shadows` and `shadows_hybrid` embed their carpet's two PNGs (about 1.03 MiB, which gzip can't shrink), so they're 1.7–1.8 MiB gzipped; without them, `shadows` is about 685 KiB.

## Wasm

- **Pin in CI:** `wasm-bindgen-cli` exactly matching `=0.2.130`, and binaryen 133 (130's `-Oz` segfaulted).
- **Rust 1.87+ enables** multivalue, mutable-globals, reference-types, sign-ext, nontrapping-fptoint and bulk-memory on wasm32. `wasm-opt` needs the matching `--enable-*` flag for each.
- **The `wasm-release` profile** is in the root `Cargo.toml`. Its `opt-level = "z"` makes `geeb-textures` 2 to 7 times slower than 3, and a per-package override gets most of that back for 62 KB gzipped ([b3-claude.md](../milestones/b3-claude.md), 2026-12-25). Still to measure: `"s"`, and the rest of the engine.
- **After the build:** `wasm-bindgen` for the web target, dropping the name and producers sections; then `wasm-opt -Oz` with `--converge`, stripping debug info and producers, with `--low-memory-unused` and the `--enable-*` flags above. Not `--all-features`: its output doesn't load in Chromium 159.
- **Try:** `+simd128` (helps png and glam; every WebGPU browser has it) and `--gufa-optimizing` (slow).
- **Nightly only, measure, don't adopt:** `-Zlocation-detail=none`, `-Zfmt-debug=none`, and `-Zbuild-std` with `panic = "immediate-abort"` (about 11% smaller in one report).
- **Tools:** `twiggy`, `wasm-tools`, and `cargo-bloat` for native.

## Native compile times

- **Linker:** mold or wild.
- **Dev profile ideas** (the current profile is in the root `Cargo.toml`): `debug = "line-tables-only"` and `codegen-units = 256`.
- **Worth measuring:** Cranelift (nightly) and sccache.
- **`target-cpu`:** `x86-64-v2` or nothing. Never `native` for distributed builds.

## Cargo lints

- **`[lints.cargo]` is stable since 1.100,** with `unused_dependencies` warning by default.
- **`tracing`** is only there for its `log` feature. Try `use tracing as _;`, then `extern crate tracing as _;`, then allow the lint in `geeb`'s manifest only. Never add `tracing-log`.
- **Platform-only dependencies** go in target tables, so the lint sees them used.
