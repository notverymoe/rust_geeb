# Models: gltf

**Checked:** 2026-11-21. **For:** model loading, after the milestones. **Detail:** `detail/gltf.md`.

- **Use `gltf = { version = "=1.4.1", default-features = false, features = ["utils"] }`,** plus `extensions` if `KHR_texture_basisu` is needed. Never enable `import`: it pulls in `image`, which `deny.toml` bans.
- **With defaults off it reads nothing itself,** which fits GEEB's async loader: parse the JSON or GLB, await VFS reads for external buffers and images, decode images through GEEB's PNG and KTX2 paths, then build CPU meshes. `data:` URIs need GEEB's own base64 decoding.
- **The risk is a crate that's alive but not releasing:** 1.4.1 dates from May 2024, and newer fixes sit unreleased. Budget a vendored fork if a fix or a missing extension becomes necessary.
- **Size:** serde and serde_json come with it. Consider a custom minimal parser only if twiggy shows them dominating the wasm build.
