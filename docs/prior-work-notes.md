# Prior work notes: GEEB's previous attempt

These are review notes on my previous engine attempt, `notverymoe/rs_good_enough_engine_basics`, written while planning the new GEEB. They record work I've already done in these areas. They aren't tasks, and they aren't part of the new design: GEEB's `CLAUDE.md` and `docs/design-brief.md` are the source of truth, and the lessons below have already been folded into them as design decisions.

The old code carries AGPLv3 headers. Anything brought across is relicensed as `MIT OR Apache-2.0`, with the SPDX header.

## Bootstrap (`crates/geeb/src/internal/bootstrap.rs`)

A `BootstrapApplication<P, T>` wrapped the real winit `ApplicationHandler`, deferring its creation until `can_create_surfaces`, and forwarded every handler method by hand.

- `can_create_surfaces` forwarded to `memory_warning` instead of `can_create_surfaces`, so the inner handler never received that callback, not even right after init. A copy-paste slip.
- Hand-written forwarding fails silently in two ways: a wrong forward (as above), or a missing one when winit adds a trait method with a default body. winit 0.31 has methods such as `exiting` that the wrapper didn't forward.
- `macos_handler` was overridden with `todo!()`, which would panic if called. The default returns `None`.
- The `unreachable!()` in the init swap can be avoided by matching on the result of `mem::replace`.
- Init happened synchronously in `can_create_surfaces`, which can't wait for an async GPU request on web.

New design: the runtime implements `ApplicationHandler` directly, and cart init runs once the GPU is ready.

## VFS (`crates/geeb/src/vfs.rs`)

The design carried over: absolute `/save/` and `/data/` roots, a read-only `/data/`, mod overlays ordered by `order.txt`, and a case-mismatch diagnostic.

Issues found:

- `order.txt` was split on `'\n'`, so a trailing newline added the overlay root itself as an overlay, and CRLF line endings left `\r` on every entry.
- The traversal check only rejected `..` components. An absolute entry also escapes, because `Path::join` with an absolute path replaces the base.
- The overlay directory scan used `?` on each entry, so one unreadable entry made the whole scan return `None`, and the caller's `unwrap_or_default()` silently dropped every overlay.
- Overlay reads fell through on any error, including permission errors and invalid UTF-8, so a broken mod file quietly loaded the original.
- Overlay reads joined an already-absolute overlay path onto the data directory, which only worked because the join replaced the base.
- Saves were written in place, so a process killed mid-write corrupted the save.
- `VFS::new` unwrapped the project directory lookup and `current_exe`, both of which can fail.
- It depended on `directories` and `thiserror`.

## Images and KTX2 (`crates/geeb/src/graphics/images/`)

Only `ktx2/mod.rs` was read in full; the other files were reviewed from detailed descriptions. My responses are in brackets.

- `texture_view_descriptor` used `format` rather than `format_view`, so the sRGB option didn't affect the default view. [Probably a bug.]
- Dimensions were clamped to at least 1 before classification, so a 2D image one pixel tall became a 1D texture, and a 3D texture with depth 0 was accepted. [The cart states what it expects: 1D data requested as 2D is promoted; 2D data requested as 1D is an error.]
- In the regular KTX2 format mapping, some `R32_*` arms appeared twice, so the later arms meant for the two-channel 32-bit formats were unreachable. [Probably a copy-paste error.]
- `6 * layers` for cube arrays was unchecked. [Probably an error.]
- Data length wasn't validated against dimensions, format and mip count, and nothing capped sizes declared in the header.
- Basis-vs-regular routing tried the Basis transcoder first and fell back to the regular path, so a corrupt Basis file was reported as an unsupported regular format. [Good point.]
- `load_image_data` preallocated 16 MiB on every call. [Fair.]
- Target format selection took an "ASTC requested" flag and otherwise mapped to BC7, BC5 or BC4, with no ETC2 or uncompressed fallback. [Fair.]
- The Basis path used a KTX crate built on top of the `basisu` port. ASTC block sizes other than 4×4 were still a TODO.
- The regular path rejected every supercompressed file, including Zstd. [Fair.]
- Mip data was concatenated mip by mip, which needs mip-major order when uploading arrays and cubes. [Good point.]
- `ImageMetadata` used full `wgpu::TextureFormat`; `wgpu-types` would do. [Didn't know about that crate; good point.]
- Every input was assumed to be KTX2. [It was an explicit KTX2 load call; dispatch on extension or magic bytes.]
