# Compressed textures: KTX2 and Basis

**Checked:** 2026-11-21; transcode costs 2026-12-20 (with 0.1.1). **For:** B3's KTX2 decoding, behind `geeb-textures`' `ktx2` feature.

## Crates

- **`ktx2 = "=0.5.0"`:** a tiny `no_std` pure-Rust parser. It doesn't decompress. The level index is at the front of the file, so levels can be fetched smallest first.
- **Zstd** through `ruzstd` 0.9.1 or later, since earlier ones have a known vulnerability ([other-crates.md](other-crates.md)). Never the `zstd` crate, which is C. `basisu` 0.1.0 asks for 0.7, which fails `cargo deny`; 0.1.1 asks for 0.9.1. Unpacking UASTC levels first is still better, since `basisu` unpacks a whole level in one go, and its `zstd` feature can then stay off.
- **`basisu = "=0.1.1"`:** a pure-Rust port of Basis v2.1.0, young, with one maintainer. It claims byte-exact output, which a third party confirmed. It has no output selection and nothing incremental, and its `unsafe` use is unverified.
  - Keep it inside its add-on, behind a one-file boundary, and plan to fork it from the start: trimming the outputs took wasm from about 1.24 MB to 0.81 MB. Fuzz the loading path.
  - The fallback is `basisu_c_sys` (the C API, needing clang 21 and a vendored libc++).
  - **Only its `Transcoder` API,** which its author calls the stable surface. The lower modules (`ktx2`, `dispatch`) are public but hidden from its docs, "for power users", and not covered by semver. None of the eight crates that depend on it use them (2026-12-25). A level is one call, but a band of a UASTC level can be handed over as a file of its own (below).
- **Assets:** UASTC LDR with Zstd is the main target, and ETC1S is supported beside it. The port can't decode XUASTC, XUBC7 or v2.50 deblocked files.
- **Damage can go unnoticed:** basisu's files have no Zstandard checksum, and a UASTC block that isn't valid still transcodes to something. Only a file that's cut short, or whose packing breaks, is an error.
- **ETC1S video looks like an array,** with a layer for each frame. Its `KTXanimData` key, or `Transcoder::is_video`, tells them apart.
- **Test files,** with the C++ tool's output for each target, are in [`test_data/basis`](../../crates/geeb_textures/test_data/basis/readme.md).
- **Two-channel targets read R and A** (checked in 0.1.1): BC5 and EAC RG11 take the colour slice's R and the alpha slice for ETC1S, and channels 0 and 3 for UASTC. ETC1S's colour slice can't hold R and G independently, so two-channel data is encoded with X in RGB and Y in A (basisu's `-separate_rg_to_color_alpha`, toktx's `--normal_mode`). Without alpha, Y comes out as 255. RGBA8 and ASTC keep the file's layout.
- **BC1 and ETC1 output are opaque:** Basis writes only four-colour BC1 blocks, so alpha reads as 1.

## Choosing the target format

- **Pick from what the adapter supports;** the order only breaks ties, and GEEB's per request is in [textures.md](../design/textures.md). BC7, then ASTC 4x4, then ETC2, then RGBA8 so loading never fails; BC4 and EAC R11 for one channel, BC5 and EAC RG11 for two. For ETC1S sources, BC1 (BC3 with alpha) and ETC2 before BC7 and ASTC: ETC1S maps almost directly onto BC1, and transcodes to it 5× faster (below), and it's a subset of ETC1, so ETC2 is close to a copy (unmeasured).
- **Desktop** has BC; **Android** has ETC2 nearly everywhere and ASTC commonly, with BC rare outside Adreno 7xx+.
- **Request every compression feature** the adapter offers at device creation.
- **On web,** transcode one mip level per job step, smallest first.

## Transcode cost

Level 0 of three Khronos sample textures, with the decode bench ([web.md](../notes/web.md), "Image decoding"), on the 5950X in Chrome 158 and Firefox 164, `+simd128`; native is 1.2–1.7× faster.

- **ETC1S colour, 2048²:** BC1 8.5–10 ms, ASTC 4x4 13–14, RGBA8 17, BC7 43–45.
- **UASTC colour and alpha, 2048×1024** (Zstd included): ASTC 4x4 27–32 ms, RGBA8 32–41, BC7 40–42, BC1 51–59. UASTC maps directly onto BC7, so BC1 is slower.
- **UASTC normal map, 1024²:** ASTC 4x4 7.6–9 ms, RGBA8 9–12, BC7 13–14.
- **No 2048² level fits a frame** in one call, and through `Transcoder` a call is the smallest step; a 1024² level is 8–14 ms.
- **A UASTC level splits into bands** through `Transcoder`, by writing each band's unpacked blocks into a KTX2 file of one level, with the original's format description. It costs nothing over calling `dispatch::transcode_uastc` on them, which is what it comes to. Bands of 16 block rows gave the same bytes as the whole level, at no extra cost, for BC1, BC3, BC5, BC7, ASTC 4x4, ETC2 and RGBA8, sides that aren't whole blocks included. At 2048², with 0.1.0 and no Zstd, in Chromium 159 and Firefox 162 (2026-12-25):

  | | Whole level | Longest band |
  |---|---|---|
  | BC7 | 58–69 ms | 2.0–2.2 |
  | ASTC 4x4 | 43–51 | 1.4–3 |
  | ETC2 | 70–77 | 2.3–3 |
  | BC5 | 109–119 | 3.5–4 |
  | RGBA8 | 50–54 | 1.6–2 |

  It also needs none of `basisu`'s `zstd` feature. ETC1S can't be split like this: a level is one compressed stream, and its blocks are predicted from the ones before.
- **ETC1S, whole levels at 2048²,** with 0.1.1 in Chromium and Firefox (2026-12-25), opaque and with alpha: ETC2 8 and 10–11 ms, BC1 12–14, BC3 15–17 with alpha, ASTC 4x4 21 and 35–39, RGBA8 16–22, BC7 43–51. ETC1, which is close to only unpacking the stream, takes 8. Inside, `basisu` unpacks the whole stream first and then converts it, so a fork or a change upstream could split the second part.

## Open

- Transcode time without `+simd128`, and for UASTC HDR (BC6H, RGB9E5); whether the port's RGB9E5 output matches the C transcoder.
- The wasm size with every output, against a trimmed fork.
- Whether basisu's and toktx's KTX2 channel labels (the DFD's `RRR`/`GGG`, `RRRG`) mark a two-channel file reliably, which would let a wrong layout warn too.
