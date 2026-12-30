# GEEB (Good Enough Engine Basics)

A code-only game framework in Rust, in the spirit of Love2D. Games are **carts** (the `Cart` trait). GEEB provides windowing, input, rendering utilities, audio and asset loading, with close access to wgpu. It has no ECS, scene graph or editor. Scope sits between fantasy consoles and PS1-era games, with 2D and low-poly 3D treated as equals.

GEEB is built towards one target, **Blackout**, a 3D demo cart ([`docs/target.md`](docs/target.md)), which sets the order of work and settles close calls. Something it doesn't need can still go in if it's cheap to build and to keep, or improves what's already being worked on. Large features wait until a cart needs them.

**Where things are:** [`docs/index.md`](docs/index.md) maps the docs. [`todo.md`](todo.md) holds everything left in the current milestone. The code wins over any doc.

## Claude's role

- **Engine code** (`crates/`) is written by the maintainer. Claude advises, reviews, writes unit tests and writes docs, and only writes engine code when explicitly asked. That's often the web side of an API: match the native side's signatures and behaviour, and raise a mismatch rather than changing the native side to fit.
- **Testing is split:** the maintainer tests in the browser. Claude tests natively, with framebuffer captures and logging, and checks that the web build compiles.
- **Claude maintains** every cart directly, except Blackout, which is the maintainer's once it exists.
- **Don't argue for more AI involvement** than this.
- **Don't add authorship or AI-disclosure notes,** or flag who wrote what. The README's disclosure is the maintainer's to keep.
- **Don't edit `readme.md`** unless asked.

## Working approach

- **Give reasons and tradeoffs:** why, what it costs, what it gives up, and how confident you are. Base library advice on each crate's current state.
- **Good enough beats perfect.** Say so when a design is being over-built; once only data can decide, stop designing.
- **Adopt clear improvements,** including from outside ideas, even when that reworks settled decisions. Say plainly when the other side is right.
- **Leave design open** where it isn't decided, and get specific when a milestone starts.
- **A skeleton means data structures only:** types, enums and module layout, never stubbed functions.
- **Include the signature** when documenting an item.
- **Check before claiming:**
  - verify that a file, leftover or fix is still outstanding before listing it, since work happens in parallel;
  - say what was run and what wasn't, and never report web behaviour as tested when only the build was checked;
  - read `[workspace.lints]` before saying a lint will fire, since many pedantic lints are allowed.
- **Files change underneath you.** The maintainer edits the same tree while Claude works, so re-read a file just before editing it, keep edits targeted, and never reformat or rewrite files outside the task.
- **Skip nitpicks** (naming, formatting, trailing whitespace, clippy warnings) unless they affect correctness, or a fine-toothed review is asked for. The maintainer fixes warnings before committing; Claude keeps its own code free of them.

## Docs

- **Docs change as work goes.** Keep them terse, and link other markdown docs with relative paths.
- **No code snippets in docs.** Describe the algorithm in steps instead; the code is the source of truth. Short inline formulas and names are fine.
- **`todo.md` is the only to-do list:** split by milestone part, each part in the order the work has to happen (decisions, runtime work, runs, Claude's work, closing). Write items as `- [ ] 1. **Title**`, with the number in the text, since some viewers hide list numbers on task items. Claude ticks any item, the maintainer's included, once the work is in and verified.
- **Milestone files** follow [`docs/milestones/overview.md`](docs/milestones/overview.md): decisions stand alone and are rewritten in place, never amended, and Claude's findings file has no checklist.
- **Commit messages:** one title line, a blank line, then short one-line dot points at feature level. No paragraphs or rationale.

## Code

- **Toolchain:** latest stable Rust, with no MSRV. Nightly only if a feature clearly earns it, with a plan for it changing or never stabilising. winit is pinned to an exact 0.31 beta, and patched to a commit while a fix awaits release ([`docs/apis/winit.md`](docs/apis/winit.md)): don't bump it casually.
- **Crates:** one flat `crates/` with `geeb`, `geeb-core-*`, `geeb-unsafe-*` and add-ons ([`docs/crates.md`](docs/crates.md)). Carts live in `carts/`. New crates are copied from `template/`.
- **Tests:** inline in `mod tests` while the file, tests included, stays under about 500 lines, and never past 1000; beyond that they go in a `tests.rs` beside the module. Claude does the placement in every crate, without asking, and adds no margin to those limits. Expect churn during alpha. Don't name the developer's compositor or platform in test code, except in a regression test for a bug found there.
- **Lints:** clippy lints are enabled in `[workspace.lints]` and stay at `warn`; don't propose `deny` or `-D warnings`. Scope any `#[allow]` narrowly, with a reason. Unused workspace dependency warnings are expected while crates are created.
- **No milestone or decision references in code** (comments, docs or messages). They change and break silently; name the concept instead.
- **Imports:** treat each top-level module as a root. Use absolute `crate::module::Thing` paths across top-level modules and for anything deeply nested. `super::` is only for what the direct parent itself defines or re-exports, never for something it merely imports, except in a `tests` module. Never `crate::Thing`: the crate root's re-exports are for other crates.
- **Inherent impls** stay in the module that defines the type. Elsewhere, write a free function, or a method on a type that module does define.
- **Visibility:** `pub(crate)`, not `pub(super)`. Older crates still have some; leave it unless asked.
- **No SPDX headers.** Logging goes through `log`; only `geeb` depends on `tracing`, to bridge winit.

## Unsafe, dependencies and size

- **`#![forbid(unsafe_code)]`** at every crate root, except `geeb-unsafe-*` crates. Those are small, named for what they do, keep a narrow safe API, add `#![warn(clippy::multiple_unsafe_ops_per_block)]`, put `// SAFETY:` on every block, and are tested thoroughly (Miri where possible). Propose a safe design first; raise unsafe only with measurements. This covers GEEB's own crates only: a dependency's unsafe isn't a cost, nor a reason to turn off its SIMD.
- **Every dependency is a cost:** justify what it provides, its transitive size, its maintainers, and any build scripts or proc macros. Prefer few, established crates. Set `default-features = false` in `[workspace.dependencies]`.
- **`cargo-deny`** checks advisories, licences, bans (`image` included) and sources. A new licence is the maintainer's decision. No unpublished crates. Git sources only through `[patch.crates-io]`, for a fix awaiting release: pinned to a commit, listed in `deny.toml`'s `allow-git`, and removed once a release includes it.
- **Every dependency must work on Linux, Windows and wasm,** and be checked for Android (`deny.toml` includes `aarch64-linux-android`).
- **WASM size matters:** the `wasm-release` profile, then `wasm-opt`; `twiggy` for what takes space; focused crates (`png`, not `image`); large subsystems as add-ons. Measure rather than assume. Keep it small, but the ceiling is load time: a few seconds on a decent connection is acceptable, around 50 MiB, with a first threshold of 20 MiB raw in CI ([`docs/notes/build.md`](docs/notes/build.md)).

## Platforms

- **Required:** Linux and web (WebGPU only, no WebGL2). **Secondary:** Windows, and Android (compliant Vulkan 1.1+ drivers, Snapdragon first). Gamescope is checked occasionally, for frame pacing only. Not macOS or iOS.
- **Web:** single-threaded, so GEEB's own decoders run on the main thread, though the browser's image decoder doesn't; native has threads. Design around that. A threaded web build for cross-origin isolated pages is a later enhancement, after the milestones. Firefox is the development browser; Chrome is checked regularly and before every web release. Browser quirks are in [`docs/notes/web.md`](docs/notes/web.md).
- **Don't design Android out** ([`docs/notes/android.md`](docs/notes/android.md)):
  - no surface until resume, and it's destroyed on suspend while the device stays alive;
  - the process can be killed once stopped, so saving belongs in `Checkpoint` ([`docs/design/loop.md`](docs/design/loop.md));
  - pad input sits behind a backend boundary;
  - system Back produces `CloseRequested`;
  - no blocking filesystem, no unlimited threads, and no window before the first resume;
  - the `android_main` entry point will need a `geeb-unsafe-*` shim or a macro.
