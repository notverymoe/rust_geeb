# Images: png

**Checked:** 2026-11-21; encoding added 2026-12-12. **For:** B3's decoding, and frame capture's encoding.

- **`png` 0.18.1, no default features.** It's pure Rust, has no unsafe, is fuzzed, and has shipped in Chrome. It depends on `fdeflate`, `crc32fast`, `flate2` and `bitflags`.
- **Encoding is in use:** `geeb`'s `capture` feature writes 8-bit RGBA through `Encoder`, tagged sRGB with `set_source_srgb`. The feature is off by default, since it adds about 60 KiB gzipped to any web build that has it, used or not.
- **0.18.1 panics on a `PLTE` chunk** whose length isn't a multiple of 3. The fix is merged but unreleased as of 2026-11-09, so check the length first.
- **API:** `Decoder` needs `BufRead + Seek`, so wrap bytes in `Cursor<&[u8]>`. Rows come from `next_row` or `read_row`.
- **On web,** decode in row chunks across job steps. Reject or flag interlaced (Adam7) files.
- **Browser decoding is opt-in only:** `createImageBitmap` is off-thread and free, but may premultiply or colour-convert, so the bytes aren't guaranteed exact. That matters for pixel art and data textures.
- **Alternatives:** zune-png (fast, some unsafe), lodepng, and qoi (trivial to decode, larger files).
- **Open:** the decode time on wasm against `createImageBitmap`; whether readback is exact; the `+simd128` gain; whether 0.18.2 has shipped.
