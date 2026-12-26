# Basis test files

Small KTX2 files made with Basis Universal's own tool, `basisu` 2.1.0, and what they transcode to. Every corner of each picture is a different colour, so a flip or a swap shows.

## Files

Each comes as UASTC and as ETC1S, unless only one is named. UASTC levels are packed with Zstandard.

- **`opaque`** and **`alpha`:** 32×32, 6 mip levels, without and with alpha.
- **`normal`:** a 32×32 normal map, 6 levels, with X in red, green and blue and Y in alpha (`-separate_rg_to_color_alpha`). It's marked as linear.
- **`array`:** 3 layers of 16×16, 5 levels.
- **`cube`:** 6 faces of 16×16, 5 levels.
- **`odd`:** 30×18, one level. Its sides aren't multiples of 4, so it can't be block-compressed.
- **`uastc-tall`:** 16×160, one level: 40 rows of blocks, so it's more than one band.
- **`uastc-unpacked`:** `alpha` without Zstandard.
- **`uastc-hdr`:** 16×16, 5 levels.

These should all be errors:

- **`reject-bottom-up`:** its `KTXorientation` says it's stored bottom row first.
- **`reject-cube-array`:** 2 cubes.
- **`reject-video`:** 3 frames of ETC1S video. Only its `KTXanimData` key tells it from an array of 3 layers.
- **`reject-volume`:** a 3D texture of 3 slices.
- **`reject-cut-short`:** `uastc-alpha` without its last 40 bytes.

The tool can't write a turned file or a 3D one (its `3d` type writes an array), so those two had their headers changed.

## Expected

`expected/` has the bytes of the whole texture for each target, named by its format. They're in the order `TextureData` has them: levels largest first, and within each its layers or faces. They're the tool's own output, and `basisu` 0.1.1, the Rust crate, gives the same for all of them.

- **`etc2rgb8`** is what the transcoder calls ETC1.
- **`rgba8` of the normal maps** has alpha copied into green, as an `Rg` load does.
- **HDR only has `bc6h`,** since the tool doesn't write its other targets out raw.
