# Milestone 8: WASM size baseline

**Question:** what does a minimal web build cost, and which settings shrink it?

**Status:** not started.

**Builds on:** 1.

**Dependencies:** none new. Research input: `../notes/build.md`.

## Done when

- The first raw and gzipped size of the milestone 1 build is recorded, before any settings change. *(Moved from milestone 1, where it was optional, 2026-11-25.)*
- A size table compares `opt-level` `s` and `z`, fat and thin LTO, and `wasm-opt -Os` and `-Oz`, each raw, gzipped and brotli-compressed.
- `twiggy top` shows where the space goes.
- The effect of `log`'s `release_max_level_warn` and of nightly `panic_immediate_abort` is measured (measure only; don't adopt).
- The chosen settings and baseline are recorded in the brief's "Measured results", so later work can report its size cost against it.
