# Build

**Checked:** 2026-11-21. Measure, don't assume.

## Size in CI

- **CI's `wasm` job reports each cart's size** in its summary, raw and gzipped. These are the modules before `wasm-bindgen` and `wasm-opt`, so they track the trend, not the shipped size.
- **Baseline (2026-12-02):** about 2.0 MiB raw and 490 KiB gzipped per cart, with the `diagnostics` feature on.

## Wasm

- **Pin in CI:** `wasm-bindgen-cli` exactly matching `=0.2.130`, and binaryen 133 (130's `-Oz` segfaulted).
- **Rust 1.87+ enables** multivalue, mutable-globals, reference-types, sign-ext, nontrapping-fptoint and bulk-memory on wasm32. `wasm-opt` needs the matching `--enable-*` flag for each.
- **The `wasm-release` profile** is in the root `Cargo.toml`. Still to measure: `opt-level` `"z"` against `"s"`.
- **After the build:** `wasm-bindgen` for the web target, dropping the name and producers sections; then `wasm-opt -Oz` with `--converge`, stripping debug info and producers, with `--low-memory-unused` and the `--enable-*` flags above.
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
