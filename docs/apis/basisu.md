# Compressed textures: KTX2 and Basis

**Checked:** 2026-11-21. **For:** later.

## Crates

- **`ktx2 = "=0.5.0"`:** a tiny `no_std` pure-Rust parser. It doesn't decompress. The level index is at the front of the file, so levels can be fetched smallest first.
- **Zstd** through `ruzstd` (0.9.1; `basisu` asks for `^0.7`, so expect two copies). Never the `zstd` crate, which is C.
- **`basisu = "=0.1.0"`:** a pure-Rust port of Basis v2.1.0, young, with one maintainer. It claims byte-exact output, which a third party confirmed. It has no output selection and nothing incremental, and its `unsafe` use is unverified.
  - Keep it inside its add-on, behind a one-file boundary, and plan to fork it from the start: trimming the outputs took wasm from about 1.24 MB to 0.81 MB. Fuzz the loading path.
  - The fallback is `basisu_c_sys` (the C API, needing clang 21 and a vendored libc++).
- **Assets:** ETC1S or UASTC LDR, with Zstd for UASTC. The port can't decode XUASTC, XUBC7 or v2.50 deblocked files.

## Choosing the target format

- **Pick from what the adapter supports;** the order only breaks ties. BC7 (BC5 for normals, BC4 for single-channel), then ASTC 4x4, then ETC2/EAC, then RGBA8 so loading never fails.
- **Desktop** has BC; **Android** has ETC2 nearly everywhere and ASTC commonly, with BC rare outside Adreno 7xx+.
- **Request every compression feature** the adapter offers at device creation.
- **On web,** transcode one mip level per job step, smallest first.

## Open

- Transcode time on wasm for 1024² and 2048², ETC1S and UASTC to BC7, with and without `+simd128`. Does a level fit in 4 ms?
- The wasm size with every output, against a trimmed fork.
