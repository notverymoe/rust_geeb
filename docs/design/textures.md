# Textures

**Status:** designed in B3. `geeb-textures` has a first PNG loader that's being rewritten onto this pipeline; the code will have the exact signatures. The format-level decisions (each format's crate, the browser path, KTX2) stay in [b3-decisions.md](../milestones/b3-decisions.md) until B3 closes.

## The pipeline

- **One pipeline for every decoded format,** so a decoder only parses. The stages are probe, plan, source, convert and write, with one async driver. A new format adds a source and nothing else. KTX2 is the exception: its levels are already in a GPU format, so it takes its own short path ([KTX2](#ktx2)).
- **Probe:** the source reads its header into the source info. That's the size, the mip levels, the pixel layout or Basis kind, the encoding (sRGB or linear), and whether it's opaque. A pixel layout is its channels (R, RG, RGB or RGBA) and its sample type (u8, u16 big- or little-endian, f16 or f32). No pixels are decoded yet.
- **Plan:** a pure function of every source's info (one for a plain load), the channel map, the accepted set and the platform. It gives the target format, and each source's path, browser or Rust. The path depends on the source alone: an opaque source of 8 bits per channel or fewer goes to the browser where it can decode it, whatever the target. All format choice lives here, so it's tested without files.
- **Source:** a synchronous pull. Each call gives the next chunk, in the layout the source announced. Sources that pick their library's output after the header, such as jxl-rs and zune-jpeg, are told the target first and announce what they'll emit. A chunk is one of:
  - rows of a level;
  - one interlaced row: a row, a first column and a column step;
  - a whole level the source built itself;
  - progress with nothing to place, such as JPEG XL between feeds.
- **Convert:** row kernels from the source's layout to the target's: the sample type, the sRGB-to-linear tables and the channel map. Matching layouts are a plain copy.
- **Writer:** the size check, from wgpu's block size and dimensions, so compressed levels are checked too. It also does the allocation and the placement, touching only the channels the current source maps. A whole level whose layout already matches is adopted without a copy. One that doesn't match is converted in bands with a yield between them, so a decoder that works in one call doesn't stall a second time.
- **Driver:** the only async code. It takes a chunk, writes it, and calls `yield_if_due`. Dropping the job stops it at its next yield.
- **The browser path is a source too.** A browser decode keeps its frame until it's read, and the read runs the same driver over `copyTo` bands of RGBA8.

## Choosing the format

- **The accepted set** is a list of wgpu `TextureFormat`s, either all sRGB for colour or all linear for data. Float formats fit either kind, since their values are linear. A mixed set is an error when the config is built.
- **The set is the only source of truth.** Files' colour tags are ignored, since tools tag data textures too.
- **Plain loads never drop channels silently.** If the set can't hold all of a source's channels, the load is an error unless its config names the channels to take, which makes it a one-source pack. This catches grey maps saved as RGB.
- **The order:** keep the source's precision first (or lose the least), then use the fewest bytes, then waste the fewest channels. KTX2 doesn't take an accepted set ([KTX2](#ktx2)).
- **Above 8 bits,** the targets are the 16- and 32-bit float formats, with one, two or four channels. 16-bit data goes to 32-bit float exactly, or to 16-bit float with rounding. There are no 16-bit normalised formats, since wgpu offers them natively only ([wgpu.md](../apis/wgpu.md)).
- **The only change of encoding is sRGB to linear, into float formats.** It goes through a lookup table (256 entries for 8-bit sources, 65,536 for 16-bit ones), and alpha is never converted.
- **Without a fitting float format,** a colour set widens grey to RGBA and drops 16-bit sources to 8 bits. A cart that wants sRGB values in a narrow format loads them as data and decodes them in its shader.
- **PNG does its share of the work.** The transformations are chosen from the `IHDR` before `read_info`: `EXPAND` always, `ALPHA` for RGB and palette sources, and `STRIP_16` unless a float format is accepted ([png.md](../apis/png.md)). Every 8-bit colour PNG then arrives already in its target layout. `STRIP_16` only saves work: convert can strip 16-bit samples too, for a set whose only float formats can't hold the source's channels.

## Limits

- **The device capabilities:** a small `Copy` value built once from the device and passed to every load. It holds the texture-compression features (BC, ETC2, ASTC) and the size limits (`max_texture_dimension_1d`, `max_texture_dimension_2d`, `max_texture_dimension_3d`, `max_texture_array_layers`), so a load never gets one without the other. ASTC HDR isn't among them, since WebGPU doesn't have it. It's plain data because `wgpu::Device` isn't `Send` on web (the workspace doesn't enable wgpu's `fragile-send-sync-non-atomic-wasm`), and jobs stay `Send`. Tests build it by hand.
- **Checked at probe,** before any decoding or allocation, against every source of a pack. A huge or hostile header fails without costing anything.
- **A guard against malicious or nonsensical sizes, not a layout check.** A tile size or count would break on upscaled textures and other layouts, so the load checks capacity and upload checks the real texture.
- **Too large is an error** whose message suggests splitting the layers across several images, loaded separately and uploaded in stages. GEEB doesn't do that itself: textures that size are rare enough for the cart to design around.
- **Maximum dimensions, by target** (WebGPU's defaults in brackets). The load doesn't know a layered image's layout, so for those it checks capacity, and upload checks each layer:
  - 1D: the pixel count against `max_texture_dimension_1d` (8192), since any image's tightly packed rows read as one line;
  - 2D: both sides against `max_texture_dimension_2d` (8192);
  - 2D array: the pixel count against `max_texture_dimension_2d`² × `max_texture_array_layers` (256);
  - cube: the face, the shorter side, against `max_texture_dimension_2d`;
  - 3D: the pixel count against `max_texture_dimension_3d`³ (2048).
- **A cart can turn the dimension checks off** for images that stay on the CPU, such as heightmaps read for collision.
- **A byte cap of about 1 GiB** always applies, since wasm32 has 4 GiB of address space.

## Targets and layers

- **The load names its target and nothing more:** 1D, 2D, 2D array, cube or 3D. The texture data reports it.
- **Layers stay in one flat image,** and the load doesn't know their layout; nothing is rearranged in memory.
- **Upload addresses the layers.** Each layer or slice is one `write_texture`, with its origin's z at the layer, the offset at the layer's corner, `bytes_per_row` the flat image's row and `rows_per_image` the layer's height. `write_texture` needs no 256-byte row alignment, so any layer width works. A vertical strip goes in one call, since its layers already sit one image apart; other layouts take a call per layer.
- **Checked at probe:** a cube's image is a strip of six square faces, its width 6× its height or its height 6× its width, in WebGPU's face order (+X, −X, +Y, −Y, +Z, −Z). A 1D target takes an image of any shape, read row after row.
- **No gutters:** layers don't bleed into each other. **Cross-shaped cubemaps** (4×3 with empty tiles) are to consider later.
- **1D textures** have a single mip level in WebGPU, so upload never generates mips for them.
- **Packing works unchanged,** since its sources are the same size.

## Mips

- **Mips come from the file or from the GPU at upload,** which arrives with B8. The pipeline never generates them.
- **Mips in separate files** are the cart's to load, writing each level into wgpu itself. A cart that wants mips built on the CPU reads the texture and builds them itself.
- **KTX2 brings its levels.** Each level is its own chunk, transcoded to the same target, smallest first on web, with a yield between levels. A level's size is rounded up to whole blocks, so a 2×2 level of a 4×4-block format is one block.
- **A `levelCount` of 0** means the file asks for a generated chain. The texture data reports it, so upload can build the chain. On a block-compressed target the GPU can't render into the texture, so the load gives one level and a warning.

## KTX2

- **Its own path, with nothing composed.** Probe, the limits and the texture data are shared with the pipeline. Then the target is picked, and each level is transcoded straight into its buffer and adopted. There's no convert step, and a KTX2 file can't be a source of a pack.
- **Only Basis-encoded KTX2.** A KTX2 file stored directly in a GPU format (no Basis, as toktx writes without `--encode`) is an error.
- **The cart asks for channels, not formats:** `R`, `Rg`, `Rgb`, `RgbSrgb`, `Rgba` or `RgbaSrgb`, named like wgpu's formats without the bit depth and sample type. The device's texture-compression features decide which formats exist (GEEB requests every one the adapter offers), so one request works on desktop, Android and web. The texture data reports the format picked. Files' transfer functions are ignored.
- **Alpha comes from the file.** BC1 and ETC2 RGB8 take only opaque output, since Basis writes no alpha into them. An opaque file can still use them under `Rgba`, since its alpha is 1; `Rgb` drops a file's alpha.
- **The order,** first available wins, with the sRGB variants for the `Srgb` requests:
  - `R`: BC4, EAC R11, ASTC 4x4, RGBA8.
  - `Rg`: BC5, EAC RG11, RGBA8.
  - `Rgb`, or `Rgba` from an opaque file: for ETC1S, BC1, ETC2 RGB8, BC7, ASTC 4x4, RGBA8; for UASTC, BC7, ASTC 4x4, ETC2 RGB8, RGBA8.
  - `Rgba` from a file with alpha: for ETC1S, BC3, ETC2 RGBA8, BC7, ASTC 4x4, RGBA8; for UASTC, BC7, ASTC 4x4, ETC2 RGBA8, RGBA8.
- **ETC1S prefers BC1, BC3 and ETC2** because it maps almost directly onto them: BC1 transcodes 5× faster than BC7, ETC1S is a subset of ETC1 so ETC2 is close to a copy, and ETC1S's quality is the limit anyway. They're also 8 bytes per block without alpha, against 16 for BC7 and ASTC. UASTC maps directly onto BC7 and ASTC ([basisu.md](../apis/basisu.md)).
- **The device's formats come from the device capabilities** ([Limits](#limits)).
- **`Rg` reads the file's R and A,** Basis's two-channel convention: the file holds X in RGB and Y in A, as basisu's `-separate_rg_to_color_alpha` and toktx's `--normal_mode` write it. BC5 and EAC RG11 put them in R and G. On RGBA8 the transcoder leaves Y in A, so the path copies A into G in place, one pass per level. ASTC keeps the file's layout and can't be fixed after transcoding, so `Rg` never uses it. A file without alpha gives a warning at probe, since Y would be 1 everywhere.
- **UASTC HDR:** `Rgb` goes to BC6H, then `Rgb9e5Ufloat`, then RGBA16F, the least preferred: 1, 4 and 8 bytes per pixel. RGB9E5 shares one exponent across R, G and B, so its brightest channel keeps 9 bits and dimmer ones lose a bit per halving, less than UASTC HDR and BC6H already lose. `Rgba` goes to RGBA16F, since BC6H has no alpha. The other requests are an error: sRGB means nothing for floats, and Basis has no one- or two-channel HDR targets.
- **A block-compressed target needs a base size that's a multiple of its block size.** wgpu checks this natively and WebGPU requires it. Otherwise the pick goes on down the order to the first uncompressed format: RGBA8, or for HDR, RGB9E5 under `Rgb` and RGBA16F under `Rgba`.
- **2D only for now.** Other targets are an error, and so are KTX2's own arrays, cubemaps and 3D textures. A flat grid of compressed tiles would need every tile block-aligned at every mip level.

## Channel packing

- **One texture can be built from several sources:** each destination channel is a channel of a source, or 0, or 1.
- **Every source is read as RGBA.** Grey is copied into R, G and B, and a missing alpha reads as 1, so a channel means the same thing whatever the file stores.
- **A plain load is a pack of one source** with its channels passed straight through, so both use every stage.
- **The sources must be the same size, and none can be KTX2.** They decode one after another into one texture, each on its own path. The format comes from the highest mapped channel and the widest source.
- **In a colour set,** colour belongs in R, G and B and data in A, which sRGB formats leave linear.

## Kernels

- **GEEB's own,** with `half` for f16, since no crate fits ([other-crates.md](../apis/other-crates.md)).
- **Samples are written as little-endian bytes,** so levels stay plain byte buffers with no alignment requirement.
