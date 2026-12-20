# B3: Claude's findings

Claude's findings for B3, with no checklist; the work is in [todo.md](../../todo.md).

## The load thrasher, natively

Run 2026-12-19 on the NVIDIA machine (KWin, Wayland, 60 Hz), in dev and release builds, with the cart's own yields.

- **Every stage passes,** and the longest gap between ticks stays at the frame interval (16.7–17.5 ms) throughout: the jobs never held up the main thread. Release matches dev, since the cart's steps spin for a fixed time.
- **Results show the tick after the spawn:** 256 reads at once, 64 reads of one path, the missing and invalid paths, the chain of 1000 awaits and the 16 manifest loaders each finish in one tick.
- **Cancellation stops at the next yield:** the last of 64 dropped loads was gone 0.49 ms after its handle dropped, one 0.5 ms step. The cart measures the drop itself, since the next tick would only show the tick interval.
- **Loads that yield between steps** (64 jobs of 100 steps, 3.2 s of work) took 117 ms across the workers, in 7 ticks.
- **Busy-looping on a fresh job** hangs, and the debug warning fires once.
- **The diagnostics files exercise on jobs** passes all 9 checks, and found the last run's number in both `/save/` and NVRAM, left by the build before the move.

## Image decoding in the browsers

Run 2026-12-20 with the decode bench (`geeb-decode-bench/web`, local and kept out of git; [web.md](../notes/web.md)), on the 5950X: Firefox 164 and Chrome 158 on Linux, sizes 1k to 4k, an 8 ms budget. "Stall" is the longest gap in a ping loop on the page's thread while the call runs; with nothing decoding it's 2.0 ms in Firefox and 2.3 ms in Chrome, so anything up to about 3 ms is noise.

- **`createImageBitmap` stalls Firefox for the whole decode:** PNG 14, 56 and 231 ms at 1k, 2k and 4k; JPEG XL lossless 443 ms at 4k. In Chrome it stays near the noise up to 2k (1.2–3.8 ms) and reaches 8–10 ms at 4k.
- **`ImageDecoder` stays near the noise in both browsers,** decoding all four formats, JPEG XL included in Firefox. The stall grows with the *input* size, not the pixel count: 4k WebP (1.3 MB) stalls 0.8 ms in Chrome, 4k PNG (32.8 MB) 11.9 ms; Firefox 3 and 7 ms. It's the decoder copying its input: passed by `transfer` instead, 4k PNG stalls 2.6 ms in Chrome (from 11.9) and 4 ms in Firefox (from 7), and decodes about 7% sooner in Chrome. Latency matches `createImageBitmap`, and is slightly lower in Chrome (4k WebP 119 against 140 ms).
- **`copyTo` RGBA blocks the page's thread for its whole run in both browsers,** not only Firefox: Chrome 1.3–1.6, 5–6 and 22–27 ms at 1k, 2k and 4k; Firefox 2–4, 10–11 and 32–33 ms. That's about 2.5 GB/s (Chrome) and 2 GB/s (Firefox) of output, the same for every format, so it's the copy, not the decode.
- **A `rect` of 256 rows per `copyTo` call slices it,** with format RGBA accepted alongside: the worst call at 4k stalls 1.5–1.9 ms in Chrome and 3–4 ms in Firefox, at the noise floor. The total stays the same in Chrome (20–25 ms at 4k, slightly under one whole call) and grows by up to 20% in Firefox (40 against 33 ms), from per-call overhead.
- **`ImageDecoder` is exact only for opaque pixels.** Against png's output, with no colour conversion and no premultiplication asked for, at 512²:
  - opaque RGB, with or without a gAMA chunk of 1.0, comes back exact in both browsers, so neither applies gamma or colour conversion;
  - RGBA with every alpha value differs in exactly the translucent pixels, the same with an sRGB chunk, a gAMA chunk or neither. Firefox changes 781,930 of the 783,360 colour bytes there, exactly as many as premultiplying png's output with rounding changes (truncating would change all 783,360), so it returns colour premultiplied and rounded despite `premultiplyAlpha: "none"`; Chrome changes 393,422, about half, which fits a round trip through premultiplied alpha. The largest difference, 198, is the texture's brightest channel under alpha 0: both wipe colour where alpha is 0;
  - an indexed file with tRNS shows the same in its translucent palette entries (Firefox 388,096 bytes, Chrome 208,896, by up to 255).
- **Asked for premultiplied colour, Firefox is exact and Chrome isn't.** Firefox matches png's output premultiplied with rounding, `round(c·a/255)`, on every variant. Chrome returns straight colour either way: against the premultiplied reference it differs in 777,471 bytes, by up to 254. The option was removed from the spec in 2022, so both ignore it, and `copyTo`'s alpha association is unspecified ([web.md](../notes/web.md)); Firefox always gives premultiplied, Chrome always straight. A model of Chrome as a premultiplied decode unpremultiplied with rounding, `round(p·255/a)`, comes within 37 and 1 bytes of both its counts. For that model, premultiplying again with rounding recovers `p` exactly for every alpha and value.
- **GEEB's premultiplied path is exact in both browsers,** on every variant: ask for premultiplied, detect the readback once from a 1×1 pixel of (200, 100, 50, 128), and premultiply again with rounding when it comes back straight. Detection found Firefox premultiplied and Chrome straight, and Chrome's straight readback premultiplied again matches `round(c·a/255)` byte for byte, so its unpremultiply loses nothing that rounding needs. Drawn over a checkerboard, the mismatched modes look as expected: Firefox's straight readback darker (premultiplied colour blended as straight), Chrome's premultiplied readback much brighter (straight colour blended as premultiplied).
- **The browsers premultiply in sRGB-encoded space, and GEEB's framebuffer is linear.** Modelled in Node for every straight colour and alpha 1–254, composited over black, mid-grey and white in linear light and encoded to 8-bit for display, against an ideal float pipeline:
  - straight colour sampled through an sRGB format and premultiplied in the shader: exact;
  - encoded-space premultiplied colour, `round(c·a/255)`, sampled through an sRGB format as if linear-premultiplied: up to 73 output steps off, 87% of cases;
  - the same unpremultiplied at load, then premultiplied in linear and stored as 8-bit sRGB: up to 10 steps for alpha 1–7 (12% of those cases off by 3 or more, worst over black), 4 for 8–31, 2 for 32 and above (mostly 1);
  - png's exact straight colour, premultiplied in linear and stored as 8-bit sRGB: never more than 1 step.
- **JPEG XL in wasm can't be sliced under a frame at 2k or more:** fed 8 KiB at a time, the longest `process` call is 12.7 ms at 2k in Chrome and 14 in Firefox, the same as at 16 KiB, so it's a floor. At 1k, 8 KiB feeds give 2.7–3 ms.
- **ETC1S to BC1 transcodes 5× faster than to BC7:** 8.5 ms (Chrome) and 9 ms (Firefox) against 43–44 ms, at 2048². UASTC goes the other way: BC1 is slower than BC7 (51 against 40 ms), since UASTC maps directly onto BC7.
- **The png crate in wasm** stays within the budget in 64-row slices at every size (at most 3.4 ms in Chrome, 6 in Firefox at 4k), at 50–80 MP/s in total.

## An `Rc` or a `RefCell` borrow held across an `.await`

Checked 2026-12-19, against `CartCtx::spawn`, for the docs section [files.md](../design/files.md) calls for.

- **An `Rc`:** one error, "future cannot be sent between threads safely". It names the value and its type, the `.await` it's held across, and `spawn`'s `Send` bound. Readable as it is.
- **A `RefCell` borrow (`RefMut`):** two errors for one mistake. The first names `NonNull<usize>` and the second `Cell<isize>`, internals the cart never wrote, and the second suggests `RwLock` or `AtomicIsize`, the wrong fix for a borrow that only has to end before the await. Both still point at the binding and the `.await`.
- **What the docs should say:** the error is about `Send`, not borrowing; end the `Rc` or the borrow before the `.await`, in a block or with `drop`, or use `Arc` with a `Mutex` for state that must live across it; and ignore the `RwLock` suggestion in the `RefCell` case.
