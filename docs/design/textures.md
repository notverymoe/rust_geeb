# Textures

**Status:** in progress in B3. Every format loads into every target, alone or packed, natively and on web, where the browser decodes what it can. KTX2's Basis files are still a design. The format-level decisions (each format's crate, the browser path, KTX2) stay in [b3-decisions.md](../milestones/b3-decisions.md) until B3 closes.

## The pipeline

- **One pipeline for every decoded format,** so a decoder only parses. The stages are probe, check, decode, convert, place and write. A new format adds a probe and a decode function, and nothing else. Compressed KTX2 is the exception: its levels are already in a GPU format, so it takes its own short path ([KTX2](#ktx2)).
- **Probe:** reads an image's header. It gives the size, the channels (grey, grey and alpha, RG, RGB or RGBA), the mip levels, and either the pixels' layout or the kind of Basis. The layout is the bits and type of a sample, and the channels' order (BGR in some KTX2 files). A single colour channel always counts as grey, whatever the file calls it. OpenEXR's channels go by name: R, G, B, A and Y, with the rest skipped. It also says whether colour is premultiplied by alpha: OpenEXR's always is by convention, and JPEG XL and KTX2 files can be. The orientation comes from Exif in JPEG, PNG and WebP, from KTX2's `KTXorientation`, and from the order of the axes in Radiance's size line; JPEG XL's decoder applies its own. The size is the stored one, before it's applied. No pixels are decoded yet, so it takes microseconds whatever the image's size, and up to about 2 ms on web for files with megabytes of metadata: short enough not to yield inside it.
- **Check:** pure functions of every image's header and the request, which give the texture's shape, its alpha mode and its transfer function, or an error. They need no files, so they're tested without them. The texture is allocated once, as zeros, after every check has passed.
- **Decode:** each format has an async function that writes straight into the texture, so a pack never holds more than one decoded image as well, and only WebP and JPEG XL hold that. It reads a row at a time, passes it through the three stages below, and calls `yield_if_due`. Dropping the job stops it at its next yield. Not every library gives a row at a time:
  - PNG, Radiance and KTX2 do;
  - JPEG gives a few at once. A progressive one's rows all depend on its last scan, so it's shown the file a scan at a time, yielding between;
  - OpenEXR gives blocks, each a tile or up to 256 rows, whose rows are written with yields between;
  - JPEG XL writes a whole image in no set order, and is fed 8 KiB of the file at a time, yielding between;
  - WebP only works in one call. Its result and JPEG XL's are then written in rows with yields, so they don't stall a second time.
- **Convert:** turns a row's samples into the texture's type and leaves its channels alone. Values too large for a 16-bit float are clamped to its largest, since infinity spreads through blurs. A row that's already in the texture's type is used as it is.
- **Place:** finds where a row's pixels go. A row is given as its number, first column and column step, so an interlaced one is nothing special. It's split into a run for each tile it crosses, and every run is evenly spaced: turning the image changes the direction, and interlacing multiplies the distance.
- **Write:** puts the channels the image fills into the texture and leaves the others alone. Pixels that already match the texture's and sit side by side are a plain copy.
- **The browser path is optional, and on by default.** The request carries the setting, so `Limits` stays something a cart makes from its device and nothing else. With it off, the load's images all take their Rust decoders on web, to compare the two or for exact values.
- **The path depends on the image alone,** whatever the target. The browser gets PNG, JPEG, WebP and JPEG XL that are opaque, of 8 bits per channel or fewer, upright, whole, and no more than 16384 pixels a side, since Chromium fails somewhere above that. Turned images go to Rust because the browsers disagree about them, and neither turns a WebP or says that it should be ([web.md](../notes/web.md)). Files are checked to be whole first, because Firefox decodes what there is of one that's cut short.
- **Whatever the browser refuses goes to the Rust decoder,** with a warning in the log if it's more than a format the browser doesn't have. So it never decides whether an image loads, and a damaged file nearly always gives the same error as natively. The exception is a PNG with a wrong checksum, which Firefox decodes anyway.
- **The caps count the Rust decoder either way,** since the browser may refuse an image that it then has to decode. So a load that passes them does in every browser, and `load` checks them once.
- **GEEB's decoders take turns,** first come first served, one load at a time on web and natively one for each core but one. A load holds its turn from before its texture is allocated until it's decoded, so memory stays near what one load takes however many are waiting. Nothing is slower for it, since the loads share the same threads, and the first ones finish much sooner. File reads and the browser's decodes take no turn, because those do overlap. The cost is that a large image holds up the small ones behind it.
- **Reads from the browser share 128 MiB,** counted in the bytes of the textures being read, whose sizes are exact by then. They're first come first served, and a texture over the whole budget is read alone. Reads do gain from overlapping, so one at a time would take twice as long, but more than this was no faster for textures up to 4096². Larger ones take about half as long again, and are rare enough.
- **Lossy colour differs a little** where Chromium decodes JPEG and WebP with subsampled colour, by up to 10 in 255 and about 1 on average. Everything else is exact or within 1. It's accepted, and exact values are what the setting is for.
- **The browser path uses the same stages.** A browser decode keeps its frame until the texture is read, and the read passes the rows of each `copyTo` band through convert, place and write. Bands are in the frame's own format where that's packed 8-bit RGB, since Firefox converts the whole frame for every band otherwise, and in RGBA8 where it's YUV. Eight are copied before waiting for any, because a wait can take a frame however short the copy was.
- **The texture's data is opaque,** with one async read that consumes it. Natively it's ready at once. On web it holds what the Rust decoders wrote, and the frames still to be written, so packs mix the two freely. If every image is in the browser, wasm's memory isn't touched until the read. Dropping the data closes its frames.

## Choosing the format

- **One load takes bytes and paths,** mixed freely, so a pack can combine a texture from a file with one the cart generated. It's given the files as an option, and a path without them is an error. Every read is queued before any is awaited, so they overlap on web, and the files are let go before the first wait. It's an async function awaited in a job, and spawns none, since a job usually loads several things.
- **The cart names one format,** with a channel mapping that has exactly that format's channels, so a mapping can't disagree with its format. The cart knows what it's loading, and its bind group layout and shader need the format anyway.
- **The requested format is the only source of truth.** Files' colour tags change nothing about how they load, since tools tag data textures too.
- **Channels adapt to the format, precision doesn't.** Grey counts as R, G and B in the mapping, and channels the mapping doesn't name are dropped, without an error. A source of more than 8 bits per channel requested in an 8-bit format is an error, found before decoding, since the header gives the bit depth and the path choice needs it anyway. 8-bit sources go into float formats freely.
- **Above 8 bits,** the targets are the 16- and 32-bit float formats, with one, two or four channels. 16-bit data goes to 32-bit float with every value still distinct, or to 16-bit float with rounding. There are no 16-bit normalised formats, since wgpu offers them natively only ([wgpu.md](../apis/wgpu.md)).
- **No change of encoding.** Samples are stored as the file has them, so an sRGB image loaded into a float format keeps its sRGB values, and OpenEXR's and Radiance's floats are linear. JPEG XL gives back the values it was made from, whatever its colour tag says, except a lossy file tagged with an ICC profile: that comes out as sRGB, or as linear light if it holds floats. A colour-space transform can be added to the request later.
- **The transfer function is reported,** as sRGB, linear, a gamma, BT.709, PQ or HLG, or not at all where the file doesn't say. It comes from PNG's `cICP`, `sRGB` or `gAMA`, in that order, JPEG XL's header and KTX2's descriptor, and OpenEXR and Radiance are always linear. JPEG and WebP only have ICC profiles, which aren't read. It matters most for HDR images, where nothing else tells the cart what the floats mean.
- **The cart can ask for one,** which rejects an image that says it's another. It's off by default, since tools tag data textures too. An image that doesn't say is taken at the cart's word, or every JPEG would be rejected, and the texture then reports what was asked for. A gamma of 2.2 isn't sRGB, so a PNG with only a `gAMA` chunk is rejected where sRGB is asked for.
- **In a pack,** only images read for their colour count, since alpha is linear wherever it comes from. If they don't agree, there's nothing to report.
- **Alpha is never converted,** since dividing by a low alpha loses colour. The cart asks for straight alpha (the default), premultiplied, or either, any other is an error, and the texture data reports which it is. An opaque texture is both. An OpenEXR file with an alpha channel has to be asked for even when it's opaque, since its header can't tell.
- **Premultiplied colour only goes with its own image's alpha.** Combining it with another image's colour or alpha is an error, whatever the cart asked for. Images read only for their alpha don't count, and straight colour can take its alpha from anywhere. The browser isn't affected, since it only gets opaque images.
- **PNG only expands:** `EXPAND` turns palettes and samples under 8 bits into 8-bit ones ([png.md](../apis/png.md)). The writer fills in a missing alpha, as it does for every format.

## Errors

- **Four kinds, by what the cart would do about them:** an invalid request (fix the cart), a file that couldn't be read (treat it as missing), an unsupported image (export it another way, or turn on its feature) and a damaged one (replace it). The detail sits inside each.
- **An image's error names it,** by its place in the load and its path if it has one.
- **An animation is an error,** since a texture holds a single image. Loading its frames as layers could be an option later, if the browser path can give them too.
- **A file cut short is an error,** in every format, unless what's missing is after the last tile a load takes. JPEG decoders tend to fill in what's missing without a word, so its rows are read in a way that notices.
- **Decoders' own messages are passed on as text,** since some have no error type in GEEB's builds, and it keeps theirs out of the public API.
- **A format whose feature is off is still recognised,** so the error can name the feature.

## Limits

- **The device capabilities:** a small `Copy` value built once from the device and passed to every load. It holds the texture-compression features (BC, ETC2, ASTC) and the size limits (`max_texture_dimension_1d`, `max_texture_dimension_2d`, `max_texture_dimension_3d`, `max_texture_array_layers`), so a load never gets one without the other. ASTC HDR isn't among them, since WebGPU doesn't have it. It's plain data because `wgpu::Device` isn't `Send` on web (the workspace doesn't enable wgpu's `fragile-send-sync-non-atomic-wasm`), and jobs stay `Send`. Tests build it by hand.
- **Checked after probe,** before any decoding or allocation, against every source of a pack. A huge or hostile header fails without costing anything.
- **Taking the first few tiles stops the decode after them,** in the formats read by rows or blocks, unless the image is turned so that they're stored last. Damage after that point goes unnoticed.
- **Dimensions are checked on the texture, not the image.** A sheet that's cut into layers can be far larger than any texture as long as the layers aren't, and the layers are known before anything is decoded.
- **Too large is an error** whose message suggests splitting the layers across several images, loaded separately and uploaded in stages. GEEB doesn't do that itself: textures that size are rare enough for the cart to design around.
- **Maximum dimensions, by target** (WebGPU's defaults in brackets):
  - 1D: every pixel in one row, against `max_texture_dimension_1d` (8192);
  - 2D: both sides against `max_texture_dimension_2d` (8192), and a 2D sheet's as well, since it isn't cut up;
  - 2D array: a layer's sides against `max_texture_dimension_2d`, and the layers against `max_texture_array_layers` (256);
  - cube: the face's side against `max_texture_dimension_2d`;
  - 3D: a slice's sides and the slices, all against `max_texture_dimension_3d` (2048).
- **Shape is checked apart from size,** so it still applies with the dimension checks off: a 2D texture takes one image, a cubemap six square faces, and tiles have to divide their image as the cart said.
- **A cart can turn the dimension checks off** for images that stay on the CPU, such as heightmaps read for collision.
- **Two byte caps** always apply, each 1 GiB by default. A web build can address 4 GiB in all and allocate 2 at once, so both at their limit still leave it half.
  - **The texture's:** every level, in the format it's loaded as. A native cart can raise it past 4 GiB, such as for a voxel atlas of 8192² layers with its tiles packed inside them. The load leaves those tiles alone: to it, they're just large layers.
  - **The transient one:** what decoding an image takes on top of its file and the texture, until it's done. The probe estimates it from the header, and the estimates were checked against real peaks. PNG, baseline JPEG, OpenEXR, Radiance and KTX2 need a row or a block, however large the image. WebP and JPEG XL are decoded whole, and progressive or multi-scan JPEG keeps all its coefficients, so theirs count in full even for one tile, which makes them a poor choice for large sheets.
  - **Zstandard counts by its window,** up to the level's size, since that's what the decoder keeps to refer back to. The file chooses it: usually 8 MiB or less, but 128 at the highest settings.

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
- **One buffer holds every level,** tightly packed, largest first, a cube's faces together within each level. That's wgpu's `MipMajor` order. The texture's byte cap covers the whole chain.
- **Of the decoded formats, only OpenEXR, in tiled files, and KTX2 of plain pixels can hold mips.** A 2D load takes them all, each block placed by its level. Where the file's levels don't match a wgpu mip chain (sizes rounded up, or separate levels for each axis, a ripmap), and for any other target, since a sheet's smaller levels blend its layers, the load takes the full-size level alone, with a warning. Packed sources must have the same levels.
- **A target takes a file's mips only if it has the same structure,** and otherwise the full-size level alone, with a warning. A 3D texture's depth halves with each level and layers stay the same, so neither can use the other's. Tiles cut from a sheet can't use the sheet's, which blend them together, but tiles that stay inside a stored layer, as in a voxel atlas, keep theirs. A 1D texture only has one level.
- **Mips in separate files** are the cart's to load, writing each level into wgpu itself. A cart that wants mips built on the CPU reads the texture and builds them itself.
- **KTX2's level sizes are checked at probe.** The file states each level's size in bytes, unpacked if it's packed, and it has to be what the format and dimensions come to. ETC1S has no fixed size, so transcoding finds out.
- **KTX2 brings its levels.** Each level is its own step, transcoded to the same target, smallest first on web, with a yield between levels. A level's size is rounded up to whole blocks, so a 2×2 level of a 4×4-block format is one block.
- **A `levelCount` of 0 loads as one level.** In KTX2 it asks for a generated chain, but whether to generate mips is the cart's decision, so the request is ignored.

## KTX2

- **Its own request and path, with nothing composed.** It's `load_compressed`, which takes one file and gives the same `TextureLoad` as `load`. They're for compressed textures in general, so other containers, such as DDS or raw Basis files, can join later. Probe, the limits and the texture data are shared with the pipeline: probe reports either pixels or a kind of Basis, and each load rejects the other's files before decoding. Then the target is picked, and each level is transcoded into its place in the buffer. basisu writes a 2D level there directly; a cube's face comes back in its own allocation and is copied in. There's no convert step, so these files can't be sources of a pack.
- **It's the format to ship,** where the pipeline is for working files: an artist keeps separate images, packed at load, and a build turns them into KTX2 with their mips. Packed data maps want UASTC, since ETC1S stores one brightness for a pixel's three channels.
- **Later: a list of requests, tried in order,** so a cart can describe a texture once and load whichever files are there, the compressed ones or the working ones. It moves on only when a file is missing, never when one is damaged or unsupported, which would hide a broken build. The order matters: a stale compressed file hides newer working ones, and on web each missing file costs a request.
- **Only Basis-encoded KTX2.** A file of plain pixels, as toktx writes without `--encode`, loads through the pipeline instead, like any other image. There its levels can be plain or packed with Zstandard or zlib, and are unpacked as their rows are read. Only what the packing refers back to is kept, 32 KiB for zlib and the frame's window for Zstandard, which the transient cap covers. Zstandard fills its window a block at a time, yielding between, before it gives the first row. Checksums are checked where the file has them. A block-compressed file without Basis is an error on either path.
- **The cart asks for channels, not formats:** `R`, `Rg`, `Rgb`, `RgbSrgb`, `Rgba` or `RgbaSrgb`, named like wgpu's formats without the bit depth and sample type. The device's texture-compression features decide which formats exist (GEEB requests every one the adapter offers), so one request works on desktop, Android and web. The texture data reports the format picked.
- **The transfer function works as it does in `load`:** it's reported, and a cart that asks for one gets an error from a file that says otherwise. It never changes which format is picked.
- **Alpha comes from the file.** BC1 and ETC2 RGB8 take only opaque output, since Basis writes no alpha into them. An opaque file can still use them under `Rgba`, since its alpha is 1; `Rgb` from a file with alpha is an error: it would stay in the blocks for BC7 and ASTC, and a cart that's compressing its textures either wants it or shouldn't have paid for it.
- **UASTC to BC7 and BC5 is the main path,** for colour and for two-channel data such as normal maps. The rest are for devices without BC, and for ETC1S files.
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
- **2D, 2D array and cube.** The request says which, in a type of its own, so nothing else can be asked for. A file holds an array's layers and a cube's faces the same way, one image after another in each level, so they're one loop, with a yield between images, and faces are in WebGPU's order. An array of cubes and a 3D texture are errors. A flat grid of compressed tiles would need every tile block-aligned at every mip level.
- **A file stored bottom row first is an error,** which says to export it the other way up. Blocks can't be turned without decoding them, and ignoring it would load the texture upside down.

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
