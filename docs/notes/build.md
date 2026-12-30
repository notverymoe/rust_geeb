# Build

**Checked:** 2026-11-21, with measurements to 2026-12-28. Measure, don't assume.

## Size in CI

- **Aim and ceiling** (2026-12-06): keep the engine small, but the ceiling is load time, not a byte count. The engine taking a few seconds to load on a decent connection is acceptable, which puts the ceiling around 50 MiB. **The first threshold is 20 MiB** in CI's raw figure; crossing it means measuring real load times in both browsers before going further.
- **CI's `wasm` job reports each cart's size** in its summary, raw and gzipped. These are the modules before `wasm-bindgen` and `wasm-opt`, so they track the trend, not the shipped size.
- **Baseline (2026-12-02):** about 2.0 MiB raw and 490 KiB gzipped per cart, with the `diagnostics` feature on.
- **CI builds with `--all-features`,** so every cart carries `capture`'s PNG encoder, about 60 KiB gzipped, though only carts that capture turn it on. A cart without it is that much smaller than CI reports.
- **At B1's close (2026-12-13):** about 2.2 MiB raw and 591–611 KiB gzipped per cart (`shadows` 641 KiB). Input, the debug tooling and winit's changes added about 55 KiB over B0, and capture the 60 KiB above.
- **At B2's close (2026-12-14):** about 2.3–2.4 MiB raw and 604–636 KiB gzipped per cart. The files, `web-sys`'s OPFS features included, added about 13 KiB gzipped, and `diagnostics` its files exercise. `shadows` and `shadows_hybrid` embed their carpet's two PNGs (about 1.03 MiB, which gzip can't shrink), so they're 1.7–1.8 MiB gzipped; without them, `shadows` is about 685 KiB.
- **`shadows` and `shadows_hybrid` load their images** instead of embedding them (2026-12-26). They're 2.8 and 2.9 MiB raw, 768 and 811 KiB gzipped, `geeb-textures` with `png` included, and the two PNGs are fetched apart, 1.03 MiB.
- **At B3's close (2026-12-28):** about 2.5–2.6 MiB raw and 645–687 KiB gzipped per cart, about 40 KiB over B2. `textures`, with every decoder, is 6.6 MiB and 2.1.
- **`shadows` and `shadows_hybrid` moved to Basis Universal** (2026-12-28). As shipped, `basisu` in place of `png` takes them from 422 and 472 KiB gzipped to 919 and 967. Their textures, fetched apart, are 10 and 9 MB in place of 1, for 16 times the texels in `shadows`, and four materials of four times the texels in `shadows_hybrid`.
- **CI's figures for carts that load textures are too high,** since building the workspace together with `--all-features` gives each of them every decoder. `shadows` and `shadows_hybrid` show as 1.6 and 1.7 MiB gzipped, and are 1.2 and 1.3 MiB built alone (`cargo build-web -p <cart>`).
- **What `geeb-textures` adds** (2026-12-26; `basisu` 2026-12-28): gzipped, as shipped (the `wasm-release` profile, `wasm-bindgen`, then `wasm-opt -Oz`, binaryen 134), in the idle cart, which is 229 KiB without it.

  | Part | Adds, alone |
  |---|---|
  | The pipeline, no formats | 45 KiB |
  | `radiance` | 4 KiB |
  | `png` | 52 KiB |
  | `ktx2`, without Basis | 65 KiB |
  | `webp` | 68 KiB |
  | `exr` | 96 KiB |
  | `jpeg` | 128 KiB |
  | `jxl` | 451 KiB |
  | `basisu`, on top of `ktx2` | 482 KiB |

  The cart comes to 455 KiB with `png`, `webp` and `ktx2`, and 938 KiB with `basisu` too, which makes the default formats. Without `basisu`, it's 1035 KiB with `jpeg` and `jxl` as well, and 1129 KiB with every other format. Half of what `basisu` adds is for conversions no load asks for ([basisu.md](../apis/basisu.md)).

## Wasm

- **Pin in CI:** `wasm-bindgen-cli` exactly matching `=0.2.130`, and binaryen 133 (130's `-Oz` segfaulted).
- **Rust 1.87+ enables** multivalue, mutable-globals, reference-types, sign-ext, nontrapping-fptoint and bulk-memory on wasm32. `wasm-opt` needs the matching `--enable-*` flag for each.
- **The `wasm-release` profile** is in the root `Cargo.toml`, at `opt-level = 3` for everything: `"z"` makes texture decoding 2 to 7 times slower (at 2048² in Chromium, PNG 162 ms against 44, JPEG 207 against 60, lossy WebP 415 against 155 and lossy JPEG XL 317 against 149), and 3 for `geeb-textures` alone gets only part of it back. After `wasm-opt`, 3 adds 38 KiB gzipped to `diagnostics` (281 to 319) and 48 to `shadows` (1373 to 1421), measured 2026-12-25. `wasm-opt`'s `-Oz` takes none of the speed back, and `-O3` is no smaller or faster.
- **After the build:** `wasm-bindgen` for the web target, dropping the name and producers sections; then `wasm-opt -Oz` with `--converge`, stripping debug info and producers, with `--low-memory-unused` and the `--enable-*` flags above. Not `--all-features`: its output doesn't load in Chromium 159.
- **`+simd128` is on** in `.cargo/config.toml`, since every WebGPU browser has it. JPEG decodes 1.8 times faster and JPEG XL 2.4, lossy WebP 8%, and PNG the same. It adds 28 KiB gzipped with every decoder in, and nothing measurable to the carts (2026-12-25). A `RUSTFLAGS` variable replaces it rather than adding to it. `wasm-opt` needs `--enable-simd`.
- **Nightly SIMD features gain nothing:** `png`'s `unstable` and `zune-jpeg`'s `portable_simd` were within noise natively and in both browsers, at 2048² (nightly of 2026-12-21, checked 2026-12-25). Nor does `target-cpu` for decoding: `x86-64-v3` was about 11% faster for Radiance and progressive JPEG, and under 4% for the rest.
- **Try:** `--gufa-optimizing` (slow).
- **Nightly only, measure, don't adopt:** `-Zlocation-detail=none`, `-Zfmt-debug=none`, and `-Zbuild-std` with `panic = "immediate-abort"` (about 11% smaller in one report).
- **Tools:** `twiggy`, `wasm-tools`, and `cargo-bloat` for native.

## Tests on web

- **A crate's web-only tests run in a real browser,** through `wasm-bindgen-test-runner`, which comes with `wasm-bindgen-cli`. Only `#[wasm_bindgen_test]` ones run there. `geeb-core-jobs` has the first, for the drain: `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner CHROMEDRIVER=/usr/bin/chromedriver cargo test -p geeb-core-jobs --lib --target wasm32-unknown-unknown`. CI's `web-tests` job runs them in Chrome.

## Native compile times

- **Linker:** mold or wild.
- **Dev profile ideas** (the current profile is in the root `Cargo.toml`): `debug = "line-tables-only"` and `codegen-units = 256`.
- **Worth measuring:** Cranelift (nightly) and sccache.
- **`target-cpu`:** `x86-64-v2` or nothing. Never `native` for distributed builds.

## Cargo lints

- **`[lints.cargo]` is stable since 1.100,** with `unused_dependencies` warning by default.
- **`tracing`** is only there for its `log` feature, and `use tracing as _;` in `geeb` keeps the lint quiet. Never add `tracing-log`.
- **Platform-only dependencies** go in target tables, so the lint sees them used.
