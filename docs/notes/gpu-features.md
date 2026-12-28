# GPU feature coverage

**Checked:** 2026-12-26. **For:** which optional WebGPU features `geeb` asks for by default. What GEEB's own machines report is in [adapters.md](adapters.md).

## Sources

- **Web:** [Web3D Survey](https://web3dsurvey.com/webgpu), the share of browsers with WebGPU that offer each feature. It counts visitors to the sites that carry it, of any age of device, and doesn't publish its sample size on the pages read.
- **Native:** the [Vulkan Hardware Database](https://vulkan.gpuinfo.org/listfeaturescore10.php?platform=android), the share of device models reported. It isn't weighted by how many people own each, and goes back further than five years, so it understates recent Android phones.
- **Neither filters by age or price.** The Adreno and Mali families below stand in for that: Adreno 7xx and 8xx and Mali Valhall are most of the target, with late Adreno 6xx at its older end.

## Coverage

Percentages on the web, except the last column: Android through Vulkan, from the matching feature or format.

| Feature | Windows | Linux | Chrome OS | macOS | Android | Firefox | Android, Vulkan |
|---|---|---|---|---|---|---|---|
| `rg11b10ufloat-renderable` | 100 | 100 | 100 | 100 | 99.8 | 100 | 98.4 |
| `indirect-first-instance` | 100 | 100 | 100 | 100 | 99.8 | 100 | 98.6 |
| `depth32float-stencil8` | 99.8 | 100 | 100 | 100 | 99.8 | 100 | 92.1 |
| `timestamp-query` | 99.9 | 99.4 | 100 | 94.5 | 97.8 | 99.9 | not read |
| `depth-clip-control` | 100 | 98.0 | 85.7 | 100 | 89.6 | 100 | 90.8 |
| `texture-compression-bc` | 100 | 86.1 | 81.0 | 90.2 | 34.7 | 99.4 | 36.6 |
| `texture-compression-etc2` | 0.1 | 62.2 | 99.9 | 95.7 | 99.8 | 22.2 | 99.9 |
| `texture-compression-astc` | 0.1 | 53.8 | 98.6 | 95.7 | 99.8 | 21.9 | 99.9 |
| `texture-compression-bc-sliced-3d` | 98.9 | 85.5 | 80.7 | 89.5 | 34.4 | 99.3 | not read |
| `texture-compression-astc-sliced-3d` | 0.1 | 53.0 | 98.3 | 95.5 | 96.1 | 21.9 | not read |
| `shader-f16` | 90.9 | 80.2 | 99.7 | 99.8 | 86.3 | 91.6 | 99.8, the shader half only |
| `float32-filterable` | 99.9 | 91.6 | 100 | 89.9 | 72.4 | 99.4 | 70.9 |
| `float32-blendable` | 99.0 | 87.0 | 81.0 | 99.4 | 54.3 | 94.7 | 58.3 |
| `bgra8unorm-storage` | 97.3 | 88.8 | 100 | 100 | 71.3 | 99.0 | not read |
| `dual-source-blending` | 99.1 | 88.9 | 99.9 | 73.9 | 71.1 | 94.1 | 64.7 |
| `clip-distances` | 91.9 | 81.3 | 80.8 | 89.6 | 33.9 | 22.8 | 57.0 |
| `primitive-index` | 90.4 | 85.4 | 99.6 | 80.8 | 97.8 | 1.1 | 93.8 |
| `texture-component-swizzle` | 91.2 | 87.4 | 99.6 | 68.4 | 97.8 | 2.9 | not read |
| `subgroups` | 79.6 | 80.3 | 73.4 | 65.7 | 82.6 | 0.3 | not read |

By mobile GPU, on the web, where a family falls short:

| Feature | Adreno 6xx | Adreno 7xx | Mali Bifrost | Mali Valhall |
|---|---|---|---|---|
| `texture-compression-bc` | 33 | 97 or more | 0 | 0 |
| `float32-filterable` | 9 | 47 | 97 or more | 97 or more |
| `float32-blendable` | 97 or more | 97 or more | 0 | 11 |
| `shader-f16` | 28 | 97 or more | 97 or more | 97 or more |
| `bgra8unorm-storage` | 1 | 48 | 97 or more | 97 or more |
| `dual-source-blending` | 97 or more | 97 or more | 64 | 42 |
| `clip-distances` | 15 | 97 or more | 0 | 0 |

Adreno 8xx is at 97 or more for all of them.

## What follows

- **Compression is never one format, but never missing.** The spec promises every adapter BC, or both ETC2 and ASTC. So all three are asked for as optional, and a load that can target each always finds one. Desktop is BC and phones are ETC2 and ASTC.
- **Safe to rely on, if something needs them:** `rg11b10ufloat-renderable`, `indirect-first-instance` and `depth32float-stencil8`. They're still not in every phone's Vulkan driver, so requiring one turns a few devices away.
- **`timestamp-query` is optional,** for profiling only.
- **Don't depend on filtering 32-bit floats.** Most Adreno 6xx and about half of 7xx can't. HDR textures that are sampled with filtering want `Rgba16Float`, which core WebGPU always filters.
- **`shader-f16` needs a second shader** wherever it's used: older desktop NVIDIA (Maxwell and Pascal) has almost none, and Adreno 6xx mostly not.
- **Avoid:** `clip-distances`, `dual-source-blending` and `float32-blendable` fail on much of Android, and `primitive-index`, `subgroups` and `texture-component-swizzle` on Firefox.
- **Compressed 3D textures** (`-sliced-3d`) are nearly as common as the formats they extend, but there's none for ETC2. Nothing in GEEB makes one: the compressed load rejects 3D files.
- **`bgra8unorm-storage`** only matters to a compute shader that writes straight to a BGRA surface. GEEB presents with a render pass, and `Rgba8Unorm` storage is core.
- **Immediates (push constants) are native only,** through wgpu 31.0.1: on web it reports `max_immediate_size` as 0 and panics in `set_immediates`. Browsers have them as a core limit of 64 bytes rather than a feature, in 76% of the survey (by the WGSL extension `immediate_address_space`; Firefox 0.2%). Use a uniform buffer with dynamic offsets, which works everywhere.
