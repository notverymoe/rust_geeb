# Crates

**Set:** 2026-12-02.

## Layout

- A virtual manifest at the root, and every crate in one flat `crates/`, each folder named after its crate with underscores (`crates/geeb_core_wgpu` for `geeb-core-wgpu`).
- Carts consume GEEB rather than make it up, so they stay in `carts/`.
- `template/` stays excluded from the workspace.
- Everything lives in the one workspace.

## Kinds

Names are hyphenated and carry the kind. The kind prefix is terse; the name after it is written in full.

- **`geeb`:** the facade carts depend on.
- **`geeb-core-*`:** the engine crates `geeb` is built from. The engine owns devices (winit, wgpu, gilrs, Kira), the loop, the job system, the framebuffer and the present.
  - **`geeb-core-wgpu`:** the GPU, the framebuffer, the present and frame capture's readback.
  - **`geeb-core-input`:** the controller, its mapping, and the input backends.
  - **`geeb-core-files`:** the VFS, NVRAM, and writing captures; its own identity type, which `geeb` fills from `geeb_main!`, so it depends on no other GEEB crate ([files.md](design/files.md)).
  - Each core crate that needs a shared type, such as the cart's identity, keeps its own copy, filled in by `geeb`, rather than sharing a types crate.
- **`geeb-unsafe-*`:** the only crates that may contain `unsafe`, each small and named for what it does (HDR metadata, Android input). They omit `forbid(unsafe_code)`, add `#![warn(clippy::multiple_unsafe_ops_per_block)]`, and put a `// SAFETY:` comment on every block. CI's `forbid-unsafe` job should use the prefix to exempt them, once the first one exists (today it checks every crate root). The prefix is long on purpose: an audit boundary should be hard to miss.
- **Add-ons:** everything optional, with names in full. Format add-ons such as PNG decoding run inside load jobs.
  - **`geeb-util-*`:** the simple ones, small helpers that record into the cart's passes or wrap one thing thinly, such as sprites, texture upload, mesh upload, a depth target and tonemapping.
  - **`geeb-*`:** the larger ones, with their own formats or state, such as glTF, fonts, animation and collision.
  - They depend on wgpu, plain data and the `geeb-core-*` crates they need, such as `geeb-core-jobs` for yielding, rather than `geeb`, unless they need a GEEB integration. No `geeb-core-*` crate depends on an add-on (a CI check for this comes with the first add-on).
  - They may assume they run inside GEEB: a linear `Rgba16Float` framebuffer, with 1.0 as paper white.
  - There's no umbrella 2D or rendering crate. Each add-on stays small.
  - **Textures:** image decoding is an add-on, `geeb-textures`, used from load jobs. A decode takes the format wanted as a hint and returns the data with the format it gave, so supercompressed and cubemap formats can transcode later; PNG gives RGBA8. The source format can be named, as for a PNG inside a compressed blob, or else is recognised from the bytes. PNG encoding stays in `geeb`, behind the `capture` feature.
