# Milestone 11 (later): Basis on WASM

**Question:** is `basisu` correct, small and robust in the browser?

**Status:** not scheduled. Run when KTX2 support comes back, once a cart needs larger textures.

**Builds on:** nothing.

**Dependencies:** `basisu` (exact pin; no defaults; `std`, `zstd`, pulling in `ruzstd`). Dev-only: `wasm-bindgen-test`. Research input: `../notes/textures.md`.

## Done when

- WASM output is byte-for-byte identical to native golden files. The corpus is generated with the upstream basisu CLI or `toktx`, and covers ETC1S and UASTC, with and without Zstd, with mipmaps, and with sizes that aren't multiples of 4. Targets: RGBA32, BC7, ETC2, ASTC 4x4.
- Size is measured for RGBA32 only against all formats, to see whether LTO strips unused transcoders.
- The amount of `unsafe` in `basisu` is counted.
- A `cargo-fuzz` target (bytes, then parse, then transcode the smallest mip to RGBA32) has run for some hours, looking for panics, huge allocations from declared dimensions, and hangs. It lives in `fuzz/`, excluded from the workspace, and runs with `cargo +nightly fuzz`. Run Miri on tiny images if unsafe code is found.
