# Asset tooling

**Checked:** 2026-11-21; most tool versions weren't re-checked. **For:** the asset pipeline, after the milestones. There's no detail file; this is the whole note.

- **The pipeline is an `xtask` CLI, not `build.rs`.** It doesn't slow every build, keeps C++ tools out of the dependency graph, and carts run it as `cargo xtask assets`. Commit the outputs, or produce them in CI. Ship a separate `geeb-cli` binary if carts need the tools outside GEEB's workspace.
- **Prefer offline C++ tools over C++ crates in the graph:** gltfpack, msdf-atlas-gen, and the basisu CLI.
- **Fonts:**
  - Standardise on msdf-atlas-gen's JSON layout, or a GEEB-owned superset of it, for every font. It covers SDF, PSDF, MSDF and MTSDF, with per-glyph advances, bounds and kerning.
  - A bitmap font becomes an atlas with `distanceRange = 0`, and an xtask converter turns BMFont files into the GEEB format.
  - Runtime TTF stays in its own feature-gated crate (`ttf-parser` plus `fontdue` or `fdsm`). Shaping, if ever needed, is `rustybuzz` or `harfrust`.
- **Atlas packing:** done at build time with `etagere`. TexturePacker's JSON is easy to import.
- **Compressed textures:** encode with the `basisu` CLI or KTX-Software's `ktx create`. Use ETC1S or UASTC LDR, with Zstd for UASTC (see `textures.md`). Stock KTX-Software can't write XUASTC yet.
- **glTF:** `gltf-transform` (meshopt, quantize, ktx2), Blender's exporter, or gltfpack. Only enable `KHR_mesh_quantization` or `EXT_meshopt_compression` output once GEEB's loader handles them. Mesh optimisation happens offline, not through the `meshopt` crate, which has a C++ dependency.
