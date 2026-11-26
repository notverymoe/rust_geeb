# Compressed textures: KTX2 and Basis Universal

**Checked:** 2026-11-21. **For:** milestone 11 (Basis on WASM), run when KTX2 support comes back. **Detail:** `detail/textures.md`.

- **Pins:** `ktx2 = "=0.5.0"` (a tiny, `no_std`, pure-Rust parser) and `ruzstd` for Zstd-supercompressed levels. Never the `zstd` crate, which wraps C libzstd.
- **The transcoder:** `basisu = "=0.1.0"`, a pure-Rust port tracking Basis v2.1.0, from a young single-maintainer project. Put it behind a cargo feature and a one-file backend boundary, and **plan to fork it from the start**: trim the outputs to the ones GEEB picks (a measured cut took it from about 1.24 MB to 0.81 MB of wasm), and fuzz the loading path. `basisu_c_sys` is the fallback.
- **Assets:** ETC1S or UASTC LDR only, with Zstd for UASTC. The Rust port can't decode XUASTC, XUBC7 or v2.50 deblocked files.
- **Choosing the target (resolved 2026-11-21):** the target comes from what the adapter supports, and the order only breaks ties: BC7 (BC5 for normal maps, BC4 for single channel), then ASTC 4x4, then ETC2/EAC, then RGBA8 so loading never fails. Every adapter has BC, or both ETC2 and ASTC. Desktop usually exposes BC alone; Android gets ASTC or ETC2. A proposed extra tie-break, not yet decided: UASTC prefers ASTC 4x4, which it maps onto almost directly.
- **Request every compression feature the adapter offers** at device creation, intersected with `adapter.features()`.
- **On web, transcode one mip level per job step,** smallest first, so a texture appears early and sharpens. The crate has no finer-grained API.
