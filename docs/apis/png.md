# Images: png

**Checked:** 2026-11-21; encoding added 2026-12-12; decode costs and browser decoding 2026-12-20. **For:** B3's decoding, and frame capture's encoding.

- **`png` 0.18.1, no default features.** It's pure Rust, has no unsafe, is fuzzed, and has shipped in Chrome. It depends on `fdeflate`, `crc32fast`, `flate2` and `bitflags`.
- **Encoding is in use:** `geeb`'s `capture` feature writes 8-bit RGBA through `Encoder`, tagged sRGB with `set_source_srgb`. The feature is off by default, since it adds about 60 KiB gzipped to any web build that has it, used or not.
- **0.18.1 panics on a `PLTE` chunk** whose length isn't a multiple of 3. The fix is merged but unreleased as of 2026-11-09, so check the length first.
- **API:** `Decoder` needs `BufRead + Seek`, so wrap bytes in `Cursor<&[u8]>`. Rows come from `next_row` or `read_row`.
- **On web,** decode in row chunks across job steps.
- **Interlaced (Adam7) files chunk too:** `next_interlaced_row` gives each pass's rows, and the public `expand_interlaced_row` scatters one into the full image, as `next_frame` does internally. Early passes have fewer, shorter rows, so chunks counted in output bytes stay even where chunks counted in rows wouldn't.
- **Decode cost on wasm** (5950X, 8-bit RGB, `+simd128`): 57–80 MP/s, Chrome faster than Firefox; 16-bit 43–50 MP/s. In 64-row chunks the longest chunk at 4096 wide is 3.4 ms in Chrome and 6 ms in Firefox, at the same total. Native is 1.35–1.9× faster. Measured with the decode bench ([web.md](../notes/web.md), "Image decoding").
- **Browser decoding** goes through `ImageDecoder` on web for hints of 8 bits per channel or fewer, at about the same latency off the main thread; `createImageBitmap` blocks Firefox's main thread ([web.md](../notes/web.md)). Opaque pixels read back exactly as png gives them, `gAMA` and `sRGB` chunks included. Translucent ones come back premultiplied in Firefox and straight but rounded through premultiplication in Chrome; premultiplied with rounding, `round(c·a/255)`, both match png's output byte for byte, Chrome's after premultiplying its readback again, but that's encoded-space premultiplication, which a linear framebuffer can't use exactly. GEEB keeps straight colour, so translucent files stay on png.
- **Alternatives:** zune-png (fast, some unsafe), lodepng, and qoi (trivial to decode, larger files).
- **Open:** whether an `iCCP` chunk is ignored like `gAMA` (try a real export through the decode bench); the `+simd128` gain; whether 0.18.2 has shipped.
