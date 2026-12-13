# Models: gltf

**Checked:** 2026-11-21. **For:** B10, and the animation add-on.

- **`gltf = { version = "=1.4.1", default-features = false, features = ["utils"] }`,** plus `extensions` for raw extension JSON. **Never `import`:** it pulls in the banned `image`.
- **With defaults off it reads nothing itself,** which suits load jobs. `Gltf::from_slice` parses `.gltf` and GLB (BIN chunk as `blob`). External buffers and images are awaited through the VFS. `data:` URIs need GEEB's own base64.
- **Accessors:** `primitive.reader(|buf| Some(&buffers[buf.index()]))`, which needs `utils`. Skins and animations are read the same way.
- **Unsupported:** `KHR_texture_basisu` and `KHR_mesh_quantization`; read them from the raw JSON.
- **Risk:** 1.4.1 dates from May 2024, with one owner and fixes sitting unreleased. Budget a vendored fork.
- **Size:** serde and serde_json, with proc macros and a monomorphised deserialiser in the wasm (unmeasured). A minimal parser only if twiggy shows them dominating.
- **Normalise on load:** flat normals and white vertex colours where missing.
- **Axes match GEEB's world** (right-handed, y up, counter-clockwise front faces), so nothing is converted. Blender is z-up, but its exporter writes y-up by default. An asset's front faces +z, towards a default camera; glTF cameras look down −z, like GEEB's.
