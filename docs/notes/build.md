# Build: wasm size, native compile times, cargo lints

Researched 2026-11-21. This is the starting point for milestone 8, which measures rather than assumes.

## Wasm (milestone 8)

- **Pin the tools in CI:** `wasm-bindgen-cli` exactly matching GEEB's `=0.2.130`, and binaryen (133 at the time; 130's `-Oz` segfaulted on a large build).
- **Rust enables** `multivalue`, `mutable-globals`, `reference-types`, `sign-ext`, `nontrapping-fptoint` and `bulk-memory` by default on wasm32 (1.87+). Current Chrome and Firefox support all of them. `wasm-opt` needs the matching `--enable-*` flags.
- **The starting pipeline:**

```toml
[profile.wasm-release]
inherits = "release"
opt-level = "z"        # measure against "s"
lto = "fat"
codegen-units = 1
panic = "abort"
strip = "debuginfo"    # keep names until the twiggy analysis is done
```

```
wasm-bindgen --target web --remove-name-section --remove-producers-section
wasm-opt -Oz --converge --strip-debug --strip-producers --low-memory-unused \
  --enable-bulk-memory --enable-nontrapping-float-to-int --enable-reference-types \
  --enable-sign-ext --enable-multivalue --enable-mutable-globals
```

- **Try, don't adopt by default:** `--gufa-optimizing` (slow, and has had bugs), and `-C target-feature=+simd128`. SIMD128 helps png, basisu and glam, and every WebGPU browser supports it. Avoid `--flatten` on its own.
- **Nightly only:** `-Zlocation-detail=none`, `-Zfmt-debug=none`, and `-Zbuild-std=std,panic_abort` with `panic = "immediate-abort"` (about 11% smaller in one third-party report). The old `-Zbuild-std-features=panic_immediate_abort` is now a compile error. Measure in a `nightly-size` CI job pinned to a dated nightly; don't adopt.
- **Tools:** `twiggy`, `wasm-tools strip` and `validate`, and `cargo-bloat` for native.
- **Open:** `z` against `s`, `-Oz` against `-Os` against `--converge`, and what immediate-abort and SIMD128 actually do to GEEB's size.

## Native compile times

- **Linker:** `mold` or `wild`.
- **Dev profile:** `debug = "line-tables-only"`, dependencies at `opt-level` 1 or 2, and `codegen-units = 256`.
- **Worth measuring:** Cranelift for dev builds (nightly), and `sccache`.
- **`target-cpu`:** ship with `x86-64-v2` or no setting. `v3` drops pre-Haswell CPUs, and `native` is never for distributed builds.

## Cargo's unused-dependency lint

- **Cargo 1.100 (2026-11-12) stabilised `[lints.cargo]`,** with `cargo::unused_dependencies` warning by default. It only warns when every target that could use the dependency is built.
- **`tracing` is a dependency only for its `log` feature,** which bridges winit's events into `log`. `use tracing as _;` in `geeb/src/lib.rs` should count as a use (unverified). Fallbacks, in order: `extern crate tracing as _;`, then `unused_dependencies = "allow"` in `geeb`'s manifest only, with a comment. Check on native and on wasm32.
- **Don't add `tracing-log`:** it bridges the other way.
- **The other cargo lints** (`unused_workspace_dependencies`, with no per-dependency exemption, `missing_lints_inheritance`, `unused_workspace_package_fields`) are also said to warn by default; their names weren't re-checked. Platform-only dependencies go in target-specific tables, so the lint sees them used.

## CI

- `actions/checkout` v7.0.1 is pinned by SHA `3d3c42e5aac5ba805825da76410c181273ba90b1`, verified against the upstream tag with `git ls-remote` on 2026-11-21.
