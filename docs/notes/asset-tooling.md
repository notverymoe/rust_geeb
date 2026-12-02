# Asset tooling

**Checked:** 2026-11-21; tool versions not re-checked.

- **An `xtask` CLI, not `build.rs`:** it doesn't slow every build, and keeps C++ tools out of the dependency graph. Commit its outputs, or build them in CI.
- **Prefer offline C++ tools** to C++ crates: gltfpack, msdf-atlas-gen, the basisu CLI.
- **Fonts:** standardise on msdf-atlas-gen's JSON (or a superset) for every font: SDF, MSDF and MTSDF, with advances, bounds and kerning. Bitmap fonts become atlases with `distanceRange = 0`, and an xtask converts BMFont. Runtime TTF would be its own add-on (`ttf-parser` with `fontdue` or `fdsm`).
- **Atlases:** packed at build time with `etagere`. TexturePacker's JSON is easy to import.
- **Compressed textures:** the `basisu` CLI or `ktx create`; ETC1S or UASTC LDR.
- **glTF:** gltf-transform, Blender's exporter, or gltfpack. Enable quantisation or meshopt output only once the loader handles it.
