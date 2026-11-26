# Models: gltf (detail)

Researched 2026-11-21.

## gltf

- **1.4.1** (May 2024), with alteous as sole owner. The repo has unreleased `KHR_materials_sheen` and `clearcoat` support, and issue #465 (January 2026) asks for a 1.4.2. The last activity was around May 2026.
- **Dependencies:** `byteorder`, `gltf-json`, `lazy_static` and `serde_json`. `gltf-json` uses serde derive, so there are build-time proc macros and a monomorphised JSON deserialiser in the wasm (unmeasured).
- **Extensions it supports:** `KHR_lights_punctual`, many `KHR_materials_*`, `KHR_texture_transform` and `EXT_texture_webp`. `KHR_texture_basisu` and `KHR_mesh_quantization` aren't supported; read them from the raw extensions JSON (the `extensions` feature).
- **With defaults off:** `Gltf::from_slice` parses `.gltf` and GLB, returning GLB's BIN chunk as `blob`. Buffers and images are `Source::Bin` or `Source::Uri`. Accessors are read with `primitive.reader(|buf| Some(&buffers[buf.index()]))`, which needs `utils`. `names` and `extras` keep extra JSON.

## Alternatives

| Option | Gives | Cost |
|---|---|---|
| `gltf` 1.4.1, defaults off | Typed API, accessor readers | Stale releases, serde proc macros |
| `gltf-json` only | Schema types | You rewrite the readers |
| A custom parser on `nanoserde` or `miniserde` | Smallest wasm | You own spec compliance and fuzzing |
| `easy-gltf` | Simple output | Pulls `image`, which is banned |
| A vendored `gltf` fork | Room for basisu and quantisation helpers | Maintenance |

## Open

- The wasm footprint after `wasm-opt`, against a minimal parser.
- Whether 1.4.2 ships.
- `KHR_mesh_quantization` and `EXT_meshopt_compression` only matter if the asset pipeline enables them (see `../asset-tooling.md`).
