# Textures

**Status:** in progress in B3. `geeb-textures` reads its sources, probes every format, and checks the request and its alpha; the pipeline from plan onwards is still a design, apart from Radiance's row reader. The format-level decisions (each format's crate, the browser path, KTX2) stay in [b3-decisions.md](../milestones/b3-decisions.md) until B3 closes.

## The pipeline

- **One pipeline for every decoded format,** so a decoder only parses. The stages are probe, plan, source, convert and write, with one async driver. A new format adds a source and nothing else. Compressed KTX2 is the exception: its levels are already in a GPU format, so it takes its own short path ([KTX2](#ktx2)).
- **Probe:** the source reads its header into the source info. That's the size, the channels (grey, grey and alpha, RG, RGB or RGBA), the mip levels, and either the pixels' layout or the kind of Basis. The layout is the bits and type of a sample, and the channels' order (BGR in some KTX2 files). A single colour channel always counts as grey, whatever the file calls it. OpenEXR's channels go by name: R, G, B, A and Y, with the rest skipped. It also says whether colour is premultiplied by alpha: OpenEXR's always is by convention, and JPEG XL and KTX2 files can be. The orientation comes from Exif in JPEG, PNG and WebP and from KTX2's `KTXorientation`; JPEG XL's decoder applies its own. The size is the stored one, before it's applied. No pixels are decoded yet, so it takes microseconds whatever the image's size, and up to about 2 ms on web for files with megabytes of metadata: short enough not to yield inside it.
- **Plan:** a pure function of every source's info (one for a plain load), the requested format with its channel mapping, and the platform. It gives each source's path, browser or Rust, its conversion, and any turn its orientation needs. Upright images, nearly all of them, never reach the code that turns. The path depends on the source alone: an opaque source of 8 bits per channel or fewer goes to the browser where it can decode it, whatever the target. It needs no files, so it's tested without them.
- **Source:** a synchronous pull. Each call gives the next chunk, in the layout the source announced. Sources that pick their library's output after the header, such as jxl-rs and zune-jpeg, are told the target first and announce what they'll emit. A chunk is one of:
  - rows of a level;
  - one interlaced row: a row, a first column and a column step;
  - a whole level the source built itself;
  - progress with nothing to place, such as JPEG XL between feeds.
- **Convert:** row kernels from the source's layout to the target's: the sample type and the channel mapping. Values too large for a 16-bit float are clamped to its largest, since infinity spreads through blurs. Matching layouts are a plain copy.
- **Writer:** the size check, from wgpu's block size and dimensions, so compressed levels are checked too. It also does the allocation and the placement, touching only the channels the current source maps. The texture is allocated once, after every header is checked, and each source writes straight into it, so a pack never holds its decoded images as well. A whole level whose layout already matches is adopted without a copy. One that doesn't match is converted in bands with a yield between them, so a decoder that works in one call doesn't stall a second time.
- **Driver:** the only async code. It takes a chunk, writes it, and calls `yield_if_due`. Dropping the job stops it at its next yield.
- **The browser path is optional, and on by default.** It's a runtime setting, so one build can compare both. With it off, every image on web takes its Rust decoder, so a problem can be tried on both paths to see which one it's in.
- **The browser path is a source too.** A browser decode keeps its frame until it's read, and the read runs the same driver over `copyTo` bands of RGBA8.

## Choosing the format

- **One load takes bytes and paths,** mixed freely, so a pack can combine a texture from a file with one the cart generated. It's given the files as an option, and a path without them is an error. Every read is queued before any is awaited, so they overlap on web, and the files are let go before the first wait. It's an async function awaited in a job, and spawns none, since a job usually loads several things.
- **The cart names one format,** with a channel mapping that has exactly that format's channels, so a mapping can't disagree with its format. The cart knows what it's loading, and its bind group layout and shader need the format anyway.
- **The requested format is the only source of truth.** Files' colour tags are ignored, since tools tag data textures too.
- **Channels adapt to the format, precision doesn't.** Grey counts as R, G and B in the mapping, and channels the mapping doesn't name are dropped, without an error. A source of more than 8 bits per channel requested in an 8-bit format is an error, found before decoding, since the header gives the bit depth and the path choice needs it anyway. 8-bit sources go into float formats freely.
- **Above 8 bits,** the targets are the 16- and 32-bit float formats, with one, two or four channels. 16-bit data goes to 32-bit float exactly, or to 16-bit float with rounding. There are no 16-bit normalised formats, since wgpu offers them natively only ([wgpu.md](../apis/wgpu.md)).
- **No change of encoding.** Samples are stored as the file has them, so an sRGB image loaded into a float format keeps its sRGB values, and JPEG XL and OpenEXR floats are already linear. A colour-space transform can be added to the request later.
- **Alpha is never converted,** since dividing by a low alpha loses colour. The cart asks for straight alpha (the default), premultiplied, or either, any other is an error, and the texture data reports which it is. An opaque texture is both. An OpenEXR file with an alpha channel has to be asked for even when it's opaque, since its header can't tell.
- **Premultiplied colour only goes with its own image's alpha.** Combining it with another image's colour or alpha is an error, whatever the cart asked for. Images read only for their alpha don't count, and straight colour can take its alpha from anywhere. The browser isn't affected, since it only gets opaque images.
- **PNG only expands:** `EXPAND` turns palettes and samples under 8 bits into 8-bit ones ([png.md](../apis/png.md)). The writer fills in a missing alpha, as it does for every format.

## Errors

- **Four kinds, by what the cart would do about them:** an invalid request (fix the cart), a file that couldn't be read (treat it as missing), an unsupported image (export it another way, or turn on its feature) and a damaged one (replace it). The detail sits inside each.
- **An image's error names it,** by its place in the load and its path if it has one.
- **Decoders' own messages are passed on as text,** since some have no error type in GEEB's builds, and it keeps theirs out of the public API.
- **A format whose feature is off is still recognised,** so the error can name the feature.

## Limits

- **The device capabilities:** a small `Copy` value built once from the device and passed to every load. It holds the texture-compression features (BC, ETC2, ASTC) and the size limits (`max_texture_dimension_1d`, `max_texture_dimension_2d`, `max_texture_dimension_3d`, `max_texture_array_layers`), so a load never gets one without the other. ASTC HDR isn't among them, since WebGPU doesn't have it. It's plain data because `wgpu::Device` isn't `Send` on web (the workspace doesn't enable wgpu's `fragile-send-sync-non-atomic-wasm`), and jobs stay `Send`. Tests build it by hand.
- **Checked after probe,** before any decoding or allocation, against every source of a pack. A huge or hostile header fails without costing anything.
- **The texture is checked, not the image.** A sheet can be far larger than any texture as long as its layers aren't, and the layers are known before anything is decoded.
- **Too large is an error** whose message suggests splitting the layers across several images, loaded separately and uploaded in stages. GEEB doesn't do that itself: textures that size are rare enough for the cart to design around.
- **Maximum dimensions, by target** (WebGPU's defaults in brackets):
  - 1D: every pixel in one row, against `max_texture_dimension_1d` (8192);
  - 2D: both sides against `max_texture_dimension_2d` (8192);
  - 2D array: a layer's sides against `max_texture_dimension_2d`, and the layers against `max_texture_array_layers` (256);
  - cube: the face's side against `max_texture_dimension_2d`;
  - 3D: a slice's sides and the slices, all against `max_texture_dimension_3d` (2048).
- **Shape is checked apart from size,** so it still applies with the dimension checks off: a 2D texture takes one image, a cubemap six square faces, and layers have to divide their image as the cart said.
- **A cart can turn the dimension checks off** for images that stay on the CPU, such as heightmaps read for collision.
- **A byte cap** always applies, on every level of the texture in the format it's loaded as, 1 GiB by default since wasm32 has 4 GiB of address space. A native cart can raise it past 4 GiB, such as for a voxel atlas of 8192² layers with its tiles packed inside them. The load leaves those tiles alone: to it, they're just large layers.

## Targets and layers

- **The load names its target:** 1D, 2D, 2D sheet, 2D array, cube or 3D. For a sheet, an array or a 3D texture it also says where the tiles or layers are in the file. The texture data reports the target.
- **A sheet is an array of tiles,** so the cart describes the tiles and the grid follows. Nothing is scaled, and a sheet that doesn't divide exactly is an error. There are five ways, and all but the last two work at any resolution:
  - a count of tiles and their aspect ratio, in any grid. The two leave only one grid that fits: splitting every tile of the smallest grid into 2 by 2, 3 by 3 and so on gives 4, 9 and so on times the tiles, so no two grids have the same count;
  - a number of rows and the ratio, for sheets where a row means something, such as an animation, and can be any length;
  - a number of columns and the ratio, one being a vertical strip;
  - a tile size in pixels, in any grid;
  - no tiles, for KTX2, which holds its layers one by one.
- **A count is exact unless it's relaxed,** which allows blanks after the last tile, up to a row less one. There's still only one grid that fits, since the next size up always adds more than a row. More sheets with the wrong number of tiles fit by accident, though, which is why it isn't the default.
- **What a count can't catch** is a sheet with 4, 9 or 16 times the tiles in the same shape: 6×16 tiles are the same image as 3×8 at twice the resolution.
- **The texture data reports the grid,** as columns and rows, whatever the cart asked for, and 1 by 1 for an image that wasn't cut up. A cart needs the columns to find a tile by its row and column. Rows with fewer tiles end in blank layers, and the cart knows how long each is.
- **A 2D sheet stays whole:** its tiles are checked and their grid reported, but it loads as one 2D texture. It can hold far more tiles than an array has layers. Nothing keeps them apart, though: filtering reads across a tile's edge, and smaller mip levels blend them, whether from the file or generated at upload. The cart samples with that in mind, or uses an array.
- **The first so many layers can be taken** from any of them, ignoring the rest, and having fewer is an error. For a 2D sheet that only checks there are enough.
- **Tiles are read left to right, then top to bottom,** of the image once it's upright.
- **The texture comes out one layer after another,** whatever the file looked like, as wgpu wants it, so the cart gets a legal size and uploads in one call. The writer does it as it goes, putting each tile's piece of a row into that tile's layer, so it costs shorter copies rather than another pass. A cube's grid is the same thing with six tiles.
- **Uploading tiles from a flat sheet was measured and turned down.** No single wgpu call describes a grid, since layers are always whole blocks of rows apart, and one `write_texture` per tile is slow on web: 226 ms of blocked page in Chromium for a 4096² sheet of 256 tiles, against 5 ms for split layers in one call. Copying each tile out of one GPU buffer is as fast, but needs rows padded to 256 bytes and a sheet within the buffer size limit. It's the fallback if splitting causes trouble.
- **KTX2 can hold several images,** an array's layers, a cube's faces or a 3D texture's slices. They're stored the same way, one after another in each level, so probe reports only how many there are, and the target decides what they become: six square ones load as a cube, an array or a 3D texture. Mips are the exception ([Mips](#mips)).
- **Every other format holds one image,** so a cube target goes by its shape: a strip of six square faces (6:1 or 1:6), or a 3:2 or 2:3 grid of them read row by row, in WebGPU's face order (+X, −X, +Y, −Y, +Z, −Z). The shape alone never makes an image a cube, since 3:2 is a common photo shape. A 1D target takes an image of any shape, read row after row.
- **No gutters or spacing between tiles,** to add if a sheet needs them. **Cross-shaped cubemaps** (4×3 with empty tiles) are to consider later.
- **1D textures** have a single mip level in WebGPU, so upload never generates mips for them.
- **Packed images have to be the same size** once upright, and give the same number of mip levels. The same target then cuts them all into the same grid.

## Mips

- **Mips come from the file or from the GPU at upload,** which arrives with B8. The pipeline never generates them.
- **One buffer holds every level,** tightly packed, largest first, a cube's faces together within each level. That's wgpu's `MipMajor` order. The byte cap covers the whole chain.
- **Of the decoded formats, only OpenEXR, in tiled files, and KTX2 of plain pixels can hold mips.** A 2D load takes them all, each block placed by its level. Where the file's levels don't match a wgpu mip chain (sizes rounded up, or separate levels for each axis, a ripmap), and for any other target, since a sheet's smaller levels blend its layers, the load takes the full-size level alone, with a warning. Packed sources must have the same levels.
- **A target takes a file's mips only if it has the same structure,** and otherwise the full-size level alone, with a warning. A 3D texture's depth halves with each level and layers stay the same, so neither can use the other's. Tiles cut from a sheet can't use the sheet's, which blend them together, but tiles that stay inside a stored layer, as in a voxel atlas, keep theirs. A 1D texture only has one level.
- **Mips in separate files** are the cart's to load, writing each level into wgpu itself. A cart that wants mips built on the CPU reads the texture and builds them itself.
- **KTX2's level sizes are checked at probe.** The file states each level's size in bytes, unpacked if it's packed, and it has to be what the format and dimensions come to. ETC1S has no fixed size, so transcoding finds out.
- **KTX2 brings its levels.** Each level is its own step, transcoded to the same target, smallest first on web, with a yield between levels. A level's size is rounded up to whole blocks, so a 2×2 level of a 4×4-block format is one block.
- **A `levelCount` of 0 loads as one level.** In KTX2 it asks for a generated chain, but whether to generate mips is the cart's decision, so the request is ignored.

## KTX2

- **Its own request and path, with nothing composed.** They're for compressed textures in general, so other containers, such as DDS or raw Basis files, can join later. Probe, the limits and the texture data are shared with the pipeline: probe reports either pixels or a kind of Basis, and each load rejects the other's files before decoding. Then the target is picked, and each level is transcoded into its place in the buffer. basisu writes a 2D level there directly; a cube's face comes back in its own allocation and is copied in. There's no convert step, so these files can't be sources of a pack.
- **It's the format to ship,** where the pipeline is for working files: an artist keeps separate images, packed at load, and a build turns them into KTX2 with their mips. Packed data maps want UASTC, since ETC1S stores one brightness for a pixel's three channels.
- **Later: a list of requests, tried in order,** so a cart can describe a texture once and load whichever files are there, the compressed ones or the working ones. It moves on only when a file is missing, never when one is damaged or unsupported, which would hide a broken build. The order matters: a stale compressed file hides newer working ones, and on web each missing file costs a request.
- **Only Basis-encoded KTX2.** A file of plain pixels, as toktx writes without `--encode`, loads through the pipeline instead, like any other image. There its levels can be plain or packed with Zstandard or zlib. A block-compressed file without Basis is an error on either path.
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
- **2D and cube.** The request says which, and a KTX2 file whose face count disagrees is an error. Each face of each level is transcoded in its own call, with a yield between, and faces are in WebGPU's order. Other targets are an error, and so are KTX2's own arrays and 3D textures. A flat grid of compressed tiles would need every tile block-aligned at every mip level.

## Channel packing

- **One texture can be built from several sources:** each destination channel is a channel of a source, or 0, or 1.
- **Every image is implicitly RGBA,** so a mapping never fails over a channel the file lacks. Grey reads as R, G and B, a missing colour channel as 0 and a missing alpha as 1. The mapping does this as it writes the target: nothing is expanded to RGBA first. The browser hands back RGBA with the same values, so both paths map the same.
- **The RGBA default passes all four channels through,** alpha included. An RGB constant sets alpha to 1 whatever the file holds.
- **A plain load is a pack of one source** with its channels passed straight through, so both use every stage.
- **The sources must be the same size, with the same mip levels, and none can be compressed KTX2.** They decode one after another into one texture, each on its own path.
- **In an sRGB format,** colour belongs in R, G and B and data in A, which sRGB formats leave linear.

## Kernels

- **GEEB's own,** with `half` for f16, since no crate fits ([other-crates.md](../apis/other-crates.md)).
- **Samples are written as little-endian bytes,** so levels stay plain byte buffers with no alignment requirement.
