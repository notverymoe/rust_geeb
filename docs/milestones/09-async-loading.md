# Milestone 9: async loading

**Question:** does one executor drive load jobs on native threads and between frames on web, and what does a decode cost on web?

**Status:** not started.

**Builds on:** 1, with milestone 8's size baseline.

**Dependencies:** `png` (no defaults), for real decodes. 0.18.1 panics on a `PLTE` chunk whose length isn't a multiple of 3, so the loader checks that until 0.18.2 ships. Research input: `../notes/images.md`.

## Done when

- One executor runs jobs on a native worker pool and between frames on web, behind one API, with wakers from `std::task::Wake` and no unsafe code.
- A job reads with `read` and `read_many`, decodes PNGs, and returns its result through `Job<T>`. A nested `async fn` loader (standing in for glTF: one file naming others) works, and so does `join_all`.
- On web, fetches run as local tasks and wake `Send` jobs; no JS object lives inside a job.
- Dropping a `Job` mid-load cancels its outstanding reads, on both platforms.
- A boot job finishes before a stand-in init runs, overlapping the GPU request.
- Frame times on web are recorded while decoding PNGs of increasing size (256² up to 2048²) in Firefox and Chrome. These numbers give the web loading guidance its rule of thumb.
- A job that holds an `Rc` across an await is tried, to see how bad the compiler error is and what the docs need to say about it.
- If the Android build is still current, a job reads from APK assets (the `Apk` source).
- The size increase over milestone 8's baseline is recorded.
