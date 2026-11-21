# Images: png (detail)

Researched 2026-11-21.

## png

- **0.18.1** (2026-02-14), an image-rs crate. The `PLTE` fix (#682) merged 2026-04-24; 0.18.2 was still unreleased as of a 2026-11-09 downstream report (issue #721).
- **0.18 API:** `Decoder` needs `BufRead + Seek`, so wrap bytes in `Cursor<&[u8]>`. `Reader::read_row` exists, Adam7 decoding is much faster, and chunks can be skipped without loading them.
- **Performance:** image-rs reports png ahead of zune-png and wuffs on average (2026-06-18). It uses `fdeflate` for decoding; `zlib-rs` is an encoding-only option, and it uses unsafe.
- **Dependencies:** `fdeflate`, `crc32fast`, `flate2` (encoding) and `bitflags`. The wasm size is unmeasured.

## On web

- **Wasm decoding** runs single-threaded on the main thread, and is probably slower than native without `+simd128` (unmeasured).
- **The browser path:** `fetch` → `Blob` → `createImageBitmap(blob, { premultiplyAlpha: "none", colorSpaceConversion: "none" })`, then either `copyExternalImageToTexture` (GPU) or an `OffscreenCanvas` with `getImageData` (CPU, a synchronous readback). WebCodecs `ImageDecoder` can also give raw RGBA in Chrome (Firefox unverified).
- **Splitting a decode:** use `Reader::next_row` or `read_row`, or feed `StreamingDecoder` byte chunks, decoding N rows per job step.

## Alternatives

- **zune-png:** fast, with some unsafe.
- **lodepng:** a port of the C library.
- **qoi:** trivial and fast to decode on wasm, but larger files and a new asset format.

## Open

- png decode time on wasm, against `createImageBitmap` plus readback.
- Whether the readback bytes are exact in Firefox and Chrome.
- The gain from `+simd128`.
- Whether 0.18.2 has shipped.
