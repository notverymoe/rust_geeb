# Images: png

**Checked:** 2026-11-21. **For:** B4.

- **`png = "=0.18.1"`, no default features.** It's pure Rust, has no unsafe, is fuzzed, and has shipped in Chrome. It depends on `fdeflate`, `crc32fast`, `flate2` and `bitflags`.
- **0.18.1 panics on a `PLTE` chunk** whose length isn't a multiple of 3. The fix is merged but unreleased as of 2026-11-09, so check the length first.
- **API:** `Decoder` needs `BufRead + Seek`, so wrap bytes in `Cursor<&[u8]>`. Rows come from `next_row` or `read_row`.
- **On web,** decode in row chunks across job steps. Reject or flag interlaced (Adam7) files.
- **Browser decoding is opt-in only:** `createImageBitmap` is off-thread and free, but may premultiply or colour-convert, so the bytes aren't guaranteed exact. That matters for pixel art and data textures.
- **Alternatives:** zune-png (fast, some unsafe), lodepng, and qoi (trivial to decode, larger files).
- **Open:** the decode time on wasm against `createImageBitmap`; whether readback is exact; the `+simd128` gain; whether 0.18.2 has shipped.
