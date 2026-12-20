# B3: remaining work

**B3** (job system): Blackout can load its level and textures without stalling a frame ([overview.md](docs/milestones/overview.md)). Started 2026-12-14. The constraints going in are in [files.md](docs/design/files.md), "Load jobs" and "The executor"; the decisions are in [b3-decisions.md](docs/milestones/b3-decisions.md).

Who does what: **hers** is runtime code and running things; **Claude's** is tests, test placement, docs, every cart but Blackout, debug tooling, and reading the logs.

## B3: jobs

### Runtime work (hers)

- [x] 1. **Dependencies:** `async-executor`, `async-task`, `futures-lite` and `rayon` in `[workspace.dependencies]`, rayon and async-executor native-only; `cargo deny` passes.
- [x] 2. **`geeb-core-jobs`:** both drivers, the cart handle, `Tick`, panics, the settings, `yield_if_due`, `JobCtx::spawn` and `adopt` with `SubJobHandle`, `join_all`, and `JobSet` and `SubJobSet`; rayon is out of the jobs crate and stays in `[workspace.dependencies]` for batch jobs later.
- [x] 3. **Wire it into `geeb`:** the runtime's calls, `CartCtx::tick`, `spawn` and `set_job_min_budget`, `JobsSettings` in the config, the `geeb::jobs` module with the generic job context lending the files weakly, and `poll_once` out of `geeb`'s public API (capture keeps it inside `geeb`).
- [ ] 4. **`geeb-images` with PNG:**
  - the crate from `template/`, depending on `geeb-core-jobs` for `yield_if_due`; features `png` (default), `jpeg`, `webp`, `jxl`, `exr`, `ktx2`;
  - the API: a source format (named, or recognised from the bytes), a wanted-format hint, an opaque image with the format it gave, in straight colour, a decode error, and a decode to await in a job; its read method, immediate where the pixels are in memory;
  - PNG to RGBA8 in row chunks, yielding between them, or to RGBA16 when the hint asks for more than 8 bits; the `PLTE` length checked unless png 0.18.2 has shipped; interlaced files expanded pass row by pass row, also yielding ([png.md](docs/apis/png.md)). `geeb` keeps PNG encoding for capture.
- [ ] 5. **`geeb-images` on web, through the browser** ([b3-claude.md](docs/milestones/b3-claude.md), "Image decoding in the browsers"):
  - Claude's draft of the web side, compiled on wasm under `forbid` and pedantic clippy with a `Send` check, but not yet run in a browser: the externs for `ImageDecoder`, its init and its decode result (`image_decoder.rs`); the registry (`registry.rs`); decode, read and `isTypeSupported` (`browser.rs`). web-sys 0.3.107 binds `VideoFrame`, `copyTo` and its options as stable, so the crate takes web-sys's `VideoFrame`, `VideoFrameCopyToOptions`, `VideoPixelFormat`, `DomRectInit` and `PlaneLayout` features, plus js-sys, wasm-bindgen-futures and thiserror;
  - the registry: JS objects and promise outcomes in a thread-local, behind `Send` keys, since a job holds no JS value across an await; each promise watched by a `spawn_local` task that writes its outcome there and wakes the job; the browser calls made inside the job, so their blocking copies stay in the drain's budget;
  - chosen for opaque sources (every JPEG; PNG with no alpha channel and no tRNS, from png's `read_info`; WebP without alpha, from image-webp's `has_alpha`) with hints of 8 bits per channel or fewer, when `isTypeSupported` accepts the type; the Rust decoders otherwise, also where `ImageDecoder` doesn't exist;
  - the input copied out of wasm memory into a JS-owned array in chunks of about 2 MB, yielding between, then handed to the decoder by `transfer`;
  - dropping the image closes its frame; dropping the job mid-decode closes the decoder, which aborts the decode;
  - read through `copyTo` with format RGBA, in bands of about 2 MB of output, into a JS-owned band array copied into the image's memory after each call, yielding between them, as a future to await in a job;
  - a rejected decode (truncated or corrupt input) reaches the job as the decode's error.
- [ ] 6. **JPEG and WebP in `geeb-images`**, behind `jpeg` and `webp` features ([other-crates.md](docs/apis/other-crates.md)):
  - `zune-jpeg` (native-only; 0.5.16 once it's stable, since 0.5.15 mis-decodes some baseline JPEGs) and `image-webp` (both targets) in `[workspace.dependencies]`; `cargo deny` passes;
  - recognised from their magic bytes; natively, each decoded in one call on a worker, to RGBA8;
  - on web, JPEG always through the browser; WebP through the browser when opaque, otherwise through image-webp in one call, stalling about 28 ms per 1k image.
- [ ] 7. **JPEG XL and OpenEXR in `geeb-images`**, behind `jxl` and `exr` features ([other-crates.md](docs/apis/other-crates.md)):
  - `jxl` (jxl-rs, with `all-simd` natively and `simd128` on web) and `exr` (default features off) in `[workspace.dependencies]`; `cargo deny` passes;
  - JPEG XL: the `process` loop, the pixel format set after the basic info (RGBA8, or RGBA16F for float images), and the output colour profile checked: sRGB for 8-bit, linear BT.709 for float, an error otherwise; natively in one call on a worker, on web fed about 8 KiB per call with a yield between; on web the browser takes opaque 8-bit images, decided from the basic info;
  - OpenEXR: half and float channels interleaved into RGBA16F, alpha 1.0 where there's none, a block at a time with a yield between on web;
  - the wasm size each feature adds, for build.md.
- [ ] 8. **KTX2 in `geeb-images`**, behind a `ktx2` feature ([basisu.md](docs/apis/basisu.md)):
  - `geeb-core-wgpu` requests every texture-compression feature the adapter offers (BC, ETC2, ASTC, and ASTC HDR natively), and carts can see which, to build the hint; today it requests none;
  - `basisu` in `[workspace.dependencies]`, used only through its `Transcoder`, behind a one-file boundary; `cargo deny` passes; its wasm size measured, against basisu.md's case for a trimmed fork;
  - the hint's accepted GPU formats, and how it names them (wgpu's `TextureFormat` or GEEB's own enum) to decide;
  - the target picked in Basis's order (ETC1S: BC1, BC7; UASTC LDR: BC7; then ASTC 4x4, ETC2, RGBA8; UASTC HDR: BC6H, RGBA16F); every mip level transcoded as its own step, with a yield between; arrays, cubemaps and video rejected.

### Runs (hers; Claude reads the logs)

- [ ] 1. **PNG frame times on web:** decoding 256² to 2048² in Firefox and Chrome through `geeb-images` in a cart, both paths, for the loading guidance: frame times stay at the interval, reads included. The decode bench has measured the browser APIs themselves ([b3-claude.md](docs/milestones/b3-claude.md)).
- [ ] 2. **The load thrasher,** natively (done; findings in [b3-claude.md](docs/milestones/b3-claude.md)) and in both browsers: a hidden tab still finishes loading; on web, a chain of awaits doesn't wait a frame for each; busy-looping on a fresh job hangs with the debug warning; a job dropped mid-decode stops at its next yield, its memory coming back, and on web a dropped browser decode closes its decoder; how much idle time Firefox and Chrome give at 60 Hz and above, and whether a GPU-bound frame's idle time makes the next frame late; and a cart that fills its frames still loads at the minimum.
- [ ] 3. **The shadows cart's still-volume builds,** natively and in both browsers.

### Claude's work

- [x] 1. **Executor survey** (before the executor decision; a research run from Claude's brief, which Claude then checks and condenses): a broad search over crates for both drivers, compared on spawn overhead (measured, since Bevy's tasks once paid heavily per spawn), wasm support, running from wakes, cancellation, `unsafe`, dependencies, maintenance and size. It covers what Bevy's tasks ran into and what it considered instead, rayon included, and whether CPU work wants a pool apart from the futures.
- [ ] 2. **The load thrasher cart** ([carts.md](docs/carts.md)): built with the stages today's jobs allow; left: truncated, corrupt and very large images (with `geeb-images`, on web through both paths), JPEG, WebP and JPEG XL, opaque and translucent, with translucent WebP's and JPEG XL's longest stalls on web measured, an HDR JPEG XL sky and an OpenEXR one, KTX2 textures at 512², 1024² and 2048² with the longest level's stall on web, and `yield_if_due` in place of the cart's own yields.
- [ ] 3. **Still-volume builds as jobs** in the shadows cart: a job per still hull, at load, ending in buffer writes on the main thread ([shadow-volumes.md](docs/notes/shadow-volumes.md)).
- [x] 4. **The `Rc` held across an await:** how bad the compiler error is, for the docs ([b3-claude.md](docs/milestones/b3-claude.md)).
- [ ] 5. **Tests:** both runners' handles, ticks, cancellation, panics, workers and drain budget are covered, `TickClock`'s tests cover which runs tick, and `yield_if_due` is covered (the future, and natively a dropped job stopping at it and a long job taking turns); `SubJobHandle` is covered (no tick delay, the context cloned, cancellation with the parent, adopting, an emptied handle's panic, a sub-job's panic raised, and never finishing once cancelled), and `join_all` is covered (order kept, every sub-job started first even from a lazy iterator, and cancellation reaching every sub-job), and both sets are covered (`JobSet`: each job's own tick delay, a cancellation reported once, `remove` handing back a live handle, dropping cancelling, an emptied handle's panic; `SubJobSet`: whichever sub-job is ready first, waiting on a cancelled sub-job, `remove`, dropping cancelling); left: the web drain's slice, capped at its deadline (needs a wasm test run), and `geeb-images` (format recognition for every format, the choice of path from the hint and the source's opacity, RGBA16 from 16-bit PNG, RGBA16F from JPEG XL and OpenEXR, JPEG XL's colour profile check, OpenEXR's interleave, KTX2's target choice from the accepted formats and the source, and the band and chunk sizes).
- [x] 6. **The diagnostics files exercise** moved onto jobs.
- [x] 7. **The decode bench** (`geeb-decode-bench`, local and kept out of git): the main-thread probe for the browser decoders (`createImageBitmap`, `ImageDecoder` with and without `transfer`, `copyTo` whole and in bands), the JPEG XL feed sweep and BC1 targets; runs read ([b3-claude.md](docs/milestones/b3-claude.md)).

## Closing B3

- [ ] 1. **Docs** (Claude): loop.md's `Tick`; files.md's job and executor sections rewritten to what's built; [b3-decisions.md](docs/milestones/b3-decisions.md) folded into both, then deleted; [b3-claude.md](docs/milestones/b3-claude.md)'s findings folded in (the `Rc` section into files.md, the image-decoding section into web.md, png.md and basisu.md), then deleted; png.md's open items answered; crates.md lists the new crates.
- [ ] 2. B3's "Done" entry in [overview.md](docs/milestones/overview.md) and [build.md](docs/notes/build.md), with WASM sizes; [index.md](docs/index.md)'s current milestone moved to B4; this file removed before the merge.
