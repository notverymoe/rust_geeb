# Compressed textures: KTX2 and Basis Universal (detail)

Researched 2026-11-21. Survey figures come from web3dsurvey and webgpu.report, which both skew towards developers.

## ktx2

- **0.5.0** (2026-04-19). Apache-2.0 and `no_std`, maintained by people around wgpu and Bevy.
- **It parses and validates** the header, the level index, the Data Format Descriptor and key/value data. `reader.levels()` yields slices that borrow the input.
- **It doesn't decompress:** Zstandard → `ruzstd` (0.9.1 current; basisu 0.1.0 asks for `^0.7`, so expect two copies unless the fork moves it), ZLIB → `miniz_oxide`, BasisLZ or UASTC → `basisu`.
- **Streaming:** the level index is at the front of the file, so a loader can read the header first, then fetch one level at a time through the VFS, smallest first.
- **Rejected:** `ktx2-rw`, which builds KTX-Software with CMake and downloads with `reqwest` at build time.

## basisu

- **0.1.0** is the only release (marcogomez, Apache-2.0, docs.rs dated 2026-09-28). abdymazhit's fork adds per-codec `astc`/`etc`/`bc` features and a newer ruzstd; that isn't in 0.1.0.
- **Not to confuse with** `basis-universal` (C++ bindings, no wasm32-unknown-unknown) or `basisu_c_sys` 0.9.1 (the official C API on native and wasm32-unknown-unknown, needing clang 21 and a vendored libc++).
- **Inputs:** ETC1S, UASTC LDR, UASTC HDR 4x4 and 6x6, ASTC HDR 6x6, raw ASTC LDR, XUASTC LDR.
- **Outputs:** BC1/3/4/5/7 and BC6H, ETC1, ETC2 RGBA, EAC R11/RG11, ASTC 4x4 (LDR and HDR), PVRTC, ATC, FXT1, and uncompressed formats.
- **Correctness:** it claims byte-exact output, and a third party matched the official v2.50 transcoder byte for byte (apart from an FMA difference on one arm64 build).
- **Features:** `std` and `zstd` (default), and `libm` for `no_std`. There's no way to pick output formats, which is why the fork trims them. Its use of `unsafe` is unverified.
- **API:** `transcode`, `transcode_image`, `transcode_into` (still allocates scratch space), `image_level_info`, `supports`. There's nothing incremental.
- **Upstream Basis:** v2.0 added XUASTC, v2.1.0 changed how HDR and XUASTC are stored in KTX2, and v2.50 added XUBC7 and deblocking. XUASTC's KTX2 supercompression ID wasn't standardised as of February 2026.

## Formats by platform

| Feature | Overall | Android | Linux |
|---|---|---|---|
| `texture-compression-bc` | 87% | 35% | 80% (AMD, Intel and NVIDIA 100%; Firefox 99%) |
| `texture-compression-etc2` | – | ~100% | 70% (AMD 1%) |
| `texture-compression-astc` | 44% | ~100% | 71% |

- The Linux ETC2 and ASTC figures probably come from ChromeOS-like or emulated paths; don't rely on them.
- Chrome on NVIDIA Lovelace was seen exposing only BC.
- **Native Android:** ETC2 is effectively universal, ASTC LDR is common (Adreno 4xx+, Mali, PowerVR), and BC is rare outside Adreno 7xx+.
- wgpu maps the WebGPU features to `TEXTURE_COMPRESSION_BC`, `_BC_SLICED_3D`, `_ETC2` and `_ASTC`.

## Alternatives

| Option | wasm32-unknown-unknown | Cost |
|---|---|---|
| `basisu` 0.1.0 | Yes | Young, single maintainer, a fork is likely |
| `basisu_c_sys` 0.9.1 | Yes, with clang 21 and a vendored libc++ | C++ in the tree |
| Binomial's Emscripten transcoder as a second module | Yes | JS glue, data copies, a second module |
| Pre-transcoded BC7 and ASTC files per platform | Yes | Bigger downloads, no transcoder |

## Open

- Transcode time on wasm in Firefox and Chrome, for 1024² and 2048², ETC1S → BC7 and UASTC → BC7, with and without `+simd128`. Does one mip level fit in about 4 ms?
- Wasm size with every output, against a trimmed fork.
- How ETC1S → BC7 compares with ETC1S → ETC2, which would settle the ETC1S side of the tie-break.
- The adapter feature sets on the NVIDIA and AMD dev machines in Firefox Nightly and Chrome.
