# Images: png

**Checked:** 2026-11-21. **For:** milestone 9 (async loading). **Detail:** `detail/images.md`.

- **Pin `png = "=0.18.1"`, with no default features.** It's pure Rust, has no unsafe code, is fuzzed, and has shipped in Chrome.
- **0.18.1 panics on a `PLTE` chunk whose length isn't a multiple of 3** when expanding. The fix is merged but 0.18.2 isn't released, so check the `PLTE` length before decoding until it ships.
- **On web, decode in row chunks across job steps** (`Reader::next_row`). Reject or flag interlaced (Adam7) PNGs, which complicate this.
- **A browser-decode path is opt-in only.** `createImageBitmap` decodes off the main thread for free, but the readback may premultiply alpha or convert colour, so the bytes aren't guaranteed exact. That matters for pixel art and data textures.
