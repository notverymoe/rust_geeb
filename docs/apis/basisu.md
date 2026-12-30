# Compressed textures: KTX2 and Basis

**Checked:** 2026-11-21; transcode costs 2026-12-20 (with 0.1.1); in use since 2026-12-27. **For:** KTX2 in `geeb-textures`, with Basis behind its `basisu` feature, which turns on `ktx2`.

## Crates

- **`ktx2 = "=0.5.0"`:** a tiny `no_std` pure-Rust parser. It doesn't decompress. The level index is at the front of the file, so levels can be fetched smallest first, though neither it nor `basisu` takes part of a file ([textures.md](../design/textures.md), "KTX2"). **It panics on a damaged file** whose format description gives a block dimension of 256 (a byte of 255), in any build (2026-12-27). **It also loops for ever on 32-bit**, so on web, on a key/value entry whose length is within 7 bytes of 4 GiB (`KeyValueDataIterator`, 2026-12-28). The probe rejects those first. With that, about 300,000 randomly damaged files loaded natively without a panic, nearly all of them Basis.
- **Zstd** through `ruzstd` 0.9.1 or later, since earlier ones have a known vulnerability ([other-crates.md](other-crates.md)). Never the `zstd` crate, which is C. `basisu` 0.1.0 asks for 0.7, which fails `cargo deny`; 0.1.1 asks for 0.9.1. UASTC levels are unpacked before `basisu` sees them, since it would unpack a whole level in one go, so its `zstd` feature is off.
- **`basisu = "=0.1.1"`:** a pure-Rust port of Basis v2.1.0, young, with one maintainer. It claims byte-exact output, which a third party confirmed. It has no output selection and nothing incremental, and little `unsafe`, all of it sound on reading (0.1.1, 2026-12-26): a zeroed allocation, a write-once cell for its tables, and byte views of padding-free tables.
  - Keep it inside its add-on, behind a one-file boundary. Fork it only if it's abandoned, and trim it then ([Wasm size](#wasm-size)). Fuzz the loading path.
  - The fallback is `basisu_c_sys` (the C API, needing clang 21 and a vendored libc++).
  - **Only its `Transcoder` API,** which its author calls the stable surface. The lower modules (`ktx2`, `dispatch`) are public but hidden from its docs, "for power users", and not covered by semver. None of the eight crates that depend on it use them (2026-12-25). A level is one call, but a band of a UASTC level can be handed over as a file of its own (below).
- **Assets:** UASTC LDR with Zstd is the main target, and ETC1S is supported beside it. The port can't decode XUASTC, XUBC7 or v2.50 deblocked files.
- **Damage can go unnoticed:** basisu's files have no Zstandard checksum, and a UASTC block that isn't valid still transcodes to something. Only a file that's cut short, or whose packing breaks, is an error.
- **ETC1S video looks like an array,** with a layer for each frame. Its `KTXanimData` key, or `Transcoder::is_video`, tells them apart.
- **Test files,** with the C++ tool's output for each target, are in [`test_data/basis`](../../crates/geeb_textures/test_data/basis/readme.md).
- **Two-channel targets read R and A** (checked in 0.1.1): BC5 and EAC RG11 take the colour slice's R and the alpha slice for ETC1S, and channels 0 and 3 for UASTC. ETC1S's colour slice can't hold R and G independently, so two-channel data is encoded with X in RGB and Y in A (basisu's `-separate_rg_to_color_alpha`, toktx's `--normal_mode`). UASTC's `RG` label is different: R and G sit side by side with nothing in alpha, so a two-channel target loses G. Without alpha, Y comes out as 255. RGBA8 and ASTC keep the file's layout.
- **toktx labels a two-channel file and basisu doesn't** (KTX-Software 4.4.2, 2026-12-28): `--normal_mode` gives `RRR` and `GGG` for ETC1S and `RRRG` for UASTC, which the probe reads as two channels. basisu 2.1.0 labels one as plain RGBA, so nothing can tell that a file asked for as `Rgba` was meant for `Rg`, or the other way round.
- **BC1 and ETC1 output are opaque:** Basis writes only four-colour BC1 blocks, so alpha reads as 1.

## Choosing the target format

- **Pick from what the adapter supports:** GEEB's table is in [textures.md](../design/textures.md). UASTC maps directly onto BC7 and ASTC 4x4. ETC1S maps almost directly onto BC1, and transcodes to it 5× faster than to BC7 (below), and it's a subset of ETC1, so ETC2 is close to a copy.
- **BC1 costs ETC1S nothing** (0.1.1, 2026-12-27, two 32² test pictures): against the same pictures as UASTC, ETC1S comes to 25.1 dB as BC1 and as RGBA8, and 25.8 as BC7, which gains from a chroma filter that's on by default. With alpha, BC3 is 25.5 and BC7 26.0. UASTC does lose to BC1: 35 dB from its RGBA8, against 49–54 for BC7.
- **Desktop** has BC; **Android** has ETC2 nearly everywhere and ASTC commonly, with BC rare outside Adreno 7xx+.
- **Request every compression feature** the adapter offers at device creation.

## Transcode cost

**The first use costs more:** `basisu` builds its BC7 tables the first time UASTC goes to BC7, in one go: 13 ms natively and 21 to 25 on web (0.1.1, 2026-12-28, in the `textures` cart).

Level 0 of three Khronos sample textures, with the decode bench ([web.md](../notes/web.md), "Image decoding"), on the 5950X in Chrome 158 and Firefox 164, `+simd128`; native is 1.2–1.7× faster.

- **ETC1S colour, 2048²:** BC1 8.5–10 ms, ASTC 4x4 13–14, RGBA8 17, BC7 43–45.
- **UASTC colour and alpha, 2048×1024** (Zstd included): ASTC 4x4 27–32 ms, RGBA8 32–41, BC7 40–42, BC1 51–59. UASTC maps directly onto BC7, so BC1 is slower.
- **UASTC normal map, 1024²:** ASTC 4x4 7.6–9 ms, RGBA8 9–12, BC7 13–14.
- **UASTC HDR, 1024² with its mips** (2026-12-28, in the `textures` cart), Zstd included: 26 ms to BC6H in Chrome and 31 in Firefox, and 43 and 51 to RGB9E5, in bands of up to 4. The port's RGB9E5 is byte for byte the C++ library's, for two files.
- **No 2048² level fits a frame** in one call; a 1024² level is 8–14 ms.
- **A UASTC level splits into bands** through `Transcoder`, by writing each band's unpacked blocks into a KTX2 file of one level, with the original's format description. It costs nothing over calling `dispatch::transcode_uastc` on them, which is what it comes to. Bands of 16 block rows gave the same bytes as the whole level, at no extra cost, for BC1, BC3, BC5, BC7, ASTC 4x4, ETC2 and RGBA8, sides that aren't whole blocks included. At 2048², with 0.1.0 and no Zstd, in Chromium 159 and Firefox 162 (2026-12-25):

  | | Whole level | Longest band |
  |---|---|---|
  | BC7 | 58–69 ms | 2.0–2.2 |
  | ASTC 4x4 | 43–51 | 1.4–3 |
  | ETC2 | 70–77 | 2.3–3 |
  | BC5 | 109–119 | 3.5–4 |
  | RGBA8 | 50–54 | 1.6–2 |

  It also needs none of `basisu`'s `zstd` feature. ETC1S can't be split like this: a level is one compressed stream, and its blocks are predicted from the ones before.
- **ETC1S, whole levels at 2048²,** with 0.1.1 in Chromium and Firefox (2026-12-25), opaque and with alpha: ETC2 8 and 10–11 ms, BC1 12–14, BC3 15–17 with alpha, ASTC 4x4 21 and 35–39, RGBA8 16–22, BC7 43–51. ETC1, which is close to only unpacking the stream, takes 8. Inside, `basisu` unpacks the whole stream first and then converts it, so a fork or a change upstream could split the second part. It needs 4 bytes a block for each slice while it does, and about 85 KiB for codebooks (measured natively, 2026-12-27).

## Wasm size

Measured 2026-12-28 with 0.1.1, in the idle cart, as shipped ([build.md](../notes/build.md)): what it adds on top of `ktx2`.

| | Raw | Gzipped |
|---|---|---|
| As published | 1074 KiB | 482 KiB |
| Only the outputs and kinds of Basis that GEEB uses | 835 KiB | 373 KiB |
| Only the pairs of them in [textures.md](../design/textures.md)'s table | 603 KiB | 247 KiB |

- **The linker can't trim it,** since the output is picked while running, so every conversion stays in. The first cut drops PVRTC, ATC, FXT1, the uncompressed outputs, XUASTC, HDR 6×6 and `.basis` files. The second drops ETC1S to BC7 and ASTC, and UASTC to BC1, BC3, ETC1 and ETC2.
- **Lookup tables are much of it:** each of ETC1S's to one colour format is 60 KiB, and there are eight. GEEB needs the two for BC1.
- **The change is small:** the arms of the dispatch are switched off, in three files, and the linker drops the rest. `geeb-textures`' tests all pass with it, the comparisons with the C++ tool's output included.

## Open

- Transcode time without `+simd128`.
