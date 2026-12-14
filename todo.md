# B2: remaining work

**B2** (VFS): Blackout can find and read its files, on native and web ([overview.md](docs/milestones/overview.md)). Started 2026-12-13. What's built is in [files.md](docs/design/files.md); the code wins wherever it disagrees.

Who does what: **hers** is runtime code and running things; **Claude's** is tests, test placement, docs, every cart but Blackout, debug tooling, and reading the logs.

## Done so far

- **The order** (2026-12-13): the milestones were renumbered to put the heavy work first: B2 VFS, B3 jobs, B4 saves, B5 HDR output, B6 PQ, B7 tonemapping, then B8 sprites with Blackout's cart, B9 audio, B10 static 3D and B11 lighting ([overview.md](docs/milestones/overview.md)).
- **`geeb-core-files`** (2026-12-13), built and tested natively (54 tests), compiling for web:
  - `Files` is its public face, forwarding to a native or web backend with matching methods, so a backend that drifts stops compiling: `read_bytes`, `read_string`, `write_bytes`, `read_nvram`, `read_nvram_string`, `write_nvram`, and `write_capture` for `geeb`, built by `Files::new(&FilesIdentity, FilesSettings)`.
  - Natively, one I/O thread does reads and writes in order, through a one-shot channel; writes are atomic (temp file, sync, rename); `check_case` enforces exact case.
  - On web, `/data/` is `fetch` (a 404 is `NotFound`), `/save/` is OPFS in the cart's own directory, and NVRAM is one `localStorage` value as base64, all as browser tasks with no executor. `/save/` operations take turns in the order asked, as natively, since browser tasks interleave at every `await`.
  - `poll_once` collects a read each tick until B3's executor exists.
- **Wired into `geeb`** (2026-12-13): `geeb_main!` takes the identity, `CartCtx::files` reaches the files, `geeb::files` re-exports their types, and captures are written through them. Checked natively with a shadows capture under `cargo run`.
- **Docs** (2026-12-13): [files.md](docs/design/files.md) rewritten to what's built; [web.md](docs/notes/web.md) gained OPFS's lack of ordering and `setItem`'s atomicity; [loop.md](docs/design/loop.md), [carts.md](docs/carts.md), [crates.md](docs/crates.md) and [overview.md](docs/milestones/overview.md) updated. In the code, `geeb-core-files` is documented throughout, module headers, `# Errors` sections and private items included, so its three documentation allows are gone; `geeb`'s files wiring is documented too.

## B2: the VFS

### Decisions (hers)

- [x] 1. **One namespace:** `/data/` (read-only) and `/save/` are mounts in one tree, with the leading `/` optional. Paths are `relative-path`'s, re-exported as `files::path`, and checked by the read or write, as std does: normalised, the mount from the first component, no climbing above the root, and no `\` or `:`.
- [x] 2. **Exact case natively:** a directory walk enforces it. On web nothing checks: OPFS is case-sensitive in Firefox and Chrome but follows the host in WebKit, and `/data/` is the server's; a native run catches a wrong-case `/data/` path first, since it's the same folder.
- [x] 3. **NVRAM and `/save/`:** NVRAM is one synchronous blob of at most 64 KiB, read from storage on every call, and the only thing checkpoints write; `/save/` reads and writes are asynchronous and atomic, of any size. No async runtime.
- [x] 4. **Errors by what a cart does about them:** `FilesError` is `NotFound` (with a case hint), `InvalidPath` (a cart bug) or `Failed` (the platform), with the detail in non-exhaustive inner enums.
- [x] 5. **Identity:** `geeb_main!` takes the cart's identity, and `geeb` converts it into `FilesIdentity`, which `Files::new` checks. Each core crate that needs an identity keeps its own type, with no shared types crate.
- [x] 6. **The dev data directory:** under Cargo, the `Executable` base means the cart's package directory, read from `CARGO_MANIFEST_DIR` at runtime, as Bevy does: `cargo run` and `cargo test` set it in any profile, nothing is baked into a binary, and a shipped build falls through to the executable's directory. The `AppData` base means `appdata/<application>/` beside the executable in `target`, keeping development saves out of the real per-user directory and apart from an installed build's; debug and release keep separate saves, and `cargo clean` wipes them. `Working` is left alone. The env vars win as given, before any of this, with no existence probing. A debugger that runs the binary directly sets `GEEB_DATA_DIR` instead. The data directory isn't checked at startup: a read from a missing one is `NotFound`. On web, `serve.sh` links the cart's `data/` beside the page.
- [x] 7. **The cart-facing identity's home:** `geeb_main!` takes the qualifier, organization and application as literals after the cart's type.
- [x] 8. **Captures through `Files`:** the capture directory resolves as the mounts do (working directory and `captures/` by default, `GEEB_CAPTURE_DIR` overriding), and `geeb` writes captures through `Files::write_capture`, hidden from carts' docs, which picks the numbered name and writes atomically on the I/O thread. No `/captures/` mount, since web would need it write-only; web offers a download, as before.

### Runtime work (hers)

- [x] 1. **The tidy** (done by Claude, who now handles test placement): `report`, `perfmon`, `tick_clock`, `frame_timing`, `present`, `controller`, `mapping`, `integrator` and the timing cart's `average` have their tests inline. `surface` (531 lines), `tracker` (779) and the timing cart's `analysis` (808) stay split.
- [x] 2. **`geeb-core-files`** (above).
- [x] 3. **Wire it into `geeb`** (finished by Claude): the identity through `geeb_main!`, `FilesSettings` in `CartConfig`, `Files` built at startup with `FilesStartError` through the fatal-error path, `CartCtx::files`, and `geeb::files` re-exporting the types carts use, `path` included. Every cart passes an identity, `geeb-<cart>` as its application.
- [x] 4. **The dev data directory** (decision 6, finished by Claude): `choose_dir` in `resolve.rs`, with the environment and the executable's directory passed in so tests drive both; the resolved directories are logged at startup.
- [x] 5. **Captures through `Files`** (decision 8, done by Claude): `runtime/capture.rs` takes each capture from reading back to writing to finished, polling its write each run, still finishing in the order asked; its file writing, naming and their tests are gone, now in `geeb-core-files`.

- [ ] 6. **Review: `PerfMon` goes blind below about 19 fps.** A frame longer than `max_dt` (53 ms by default) lets the fallback tick run more than `max_dt / 2` after the last present, so `on_tick` takes it for idling and calls `perf_mon.reset()`; under a steady GPU-bound 50–60 ms a frame, `average_frame_time()` stays `None`, or fills only in the fastest windows and reads low. Found in the shadows benchmarks at 4K with 4× MSAA. Idling and drawing slowly need telling apart.

### Runs (hers; Claude reads the logs)

- [ ] 1. **Native:** the startup log's directories under `cargo run`, a read, a wrong-case read and its hint, a read with no data directory as `NotFound`, `GEEB_DATA_DIR` and `GEEB_SAVE_DIR`, a `/save/` round trip, and NVRAM surviving a restart.
- [ ] 2. **Web, in Firefox and Chrome:** a `/data/` read, a missing file as `NotFound`, a name with a space or `#`, a `/save/` round trip in OPFS, a write and a read of one file started together reading the new contents, NVRAM, and both surviving a reload.

### Claude's work

- [x] 1. **Tests for `geeb-core-files`:** paths, the case check, the one-shot, both resolvers, the web helpers, the identity check, and the native backend end to end.
- [x] 2. **The scripts serve a cart's data:** `serve.sh` links `carts/<cart>/data` to `target/web/data`, replacing the last cart's link; `package.sh` copies it beside the binary and into the web build.
- [x] 3. **files.md rewritten in place** to what's built: the mounts and paths, exact case, ordering, NVRAM against `/save/`, the errors, the identity, the directories and their overrides, and `poll_once` until B3.
- [x] 4. **B2's milestone files:** skipped. B2 was designed and built in one go, so its decisions went straight into files.md, where closing would have folded them.
- [x] 5. **crates.md:** the core crates listed, `geeb-core-files` included.
- [ ] 6. **A files exercise in the diagnostics cart:** a `data/` folder for it, with a file named with a space and a `#`; reading it, a wrong-case read, a missing file, a round trip through `/save/` and NVRAM, a write and a read of one file started in the same tick, and logging each result, to drive the runs.
- [ ] 7. **A mutation run** over `geeb-core-files`.

## Closing B2

- [ ] 1. **`geeb-core-files`'s temporary lint allows** (hers): `dead_code`, `unreachable_pub` and `empty_structs_with_brackets` at the top of `lib.rs` removed, and what they hide fixed (the documentation allows are gone already).
- [ ] 2. **Docs** (Claude): files.md checked again against what's built, after the runs.
- [ ] 3. B2's "Done" entry in [overview.md](docs/milestones/overview.md), with WASM sizes (`web-sys` gained OPFS's features); [index.md](docs/index.md)'s current milestone moved to B3; this file removed before the merge.
