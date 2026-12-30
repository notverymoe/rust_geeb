# Textures

**Status:** built (B3), in `geeb-textures`, an add-on used from jobs. Every format loads into every target, alone or packed, natively and on web, where the browser decodes what it can, and KTX2's Basis files load as compressed 2D textures, 2D arrays and cubemaps. Those can also be streamed, small mip levels first. Uploads are spread over frames by `TextureUpload`, and between textures by `TextureUploadQueue`, both in `geeb-util-wgpu`. Generating mips comes with B8.

## Formats

- **Each is behind a feature,** and recognised by the file's first bytes, whatever its name:

  | Feature | Decoder | Gives |
  |---|---|---|
  | `png` *(default)* | `png` | 8 or 16 bits |
  | `webp` *(default)* | `image-webp` | 8 bits |
  | `ktx2` *(default)* | `ktx2`, with `ruzstd` and `flate2` | plain pixels, as they're stored |
  | `basisu` *(default)* | `basisu`; turns on `ktx2` | a compressed format the device takes |
  | `jpeg` | `zune-jpeg` | 8 bits |
  | `jxl` | `jxl` (jxl-rs) | 8 or 16 bits, or floats |
  | `exr` | `exr` | 16- or 32-bit floats |
  | `radiance` | GEEB's own | floats |

- **The defaults** are exact images, lossy ones, and textures that stay compressed on the GPU. WebP is the lossy one since its decoder is about half the size of JPEG's and it has alpha. `basisu` is apart from `ktx2` so that a cart can load plain pixels without the transcoder, which is the largest of them ([build.md](../notes/build.md)).
- **The rest are opt-in:** JPEG for files from elsewhere, such as downloaded glTF models; JPEG XL, whose lossy floats suit skies (0.27 MB for 4k×2k, against 24 to 27 as OpenEXR); OpenEXR; and Radiance for downloaded skies. `web-formats` turns on the four that browsers decode too.
- **`geeb` keeps PNG encoding,** for frame capture.

### What to ship

Measured in the `textures` cart ([web.md](../notes/web.md), "Loading textures"):

- **KTX2 is the format GEEB is built around.** The others are there for workflows that can't convert their images first.
- **UASTC, in KTX2 with its mips,** for nearly everything. It's the only one that loads at 2048² without a late frame at 180 Hz in both browsers, and it's a quarter of RGBA8's size to upload and keep.
- **The first UASTC texture stalls** for 21 to 25 ms on web while `basisu` builds its tables, so load a small one behind a loading screen.
- **ETC1S** for smaller files, at half UASTC's size on the GPU if they're opaque. Keep it to 1024² or so on web: a 2048² image is one step of 12 to 21 ms.
- **WebP decodes in one step.** On web that blocks the page for about 50 ms at 1024² and 200 at 2048², for those the browser can't take, such as any with alpha. Load them up front there, in a boot set or behind loading screens.
- **HDR skies** as UASTC HDR, or as JPEG XL up front.
- **PNG** while working.

## The pipeline

- **One pipeline for every decoded format,** so a decoder only parses. The stages are probe, check, decode, convert, place and write. A new format adds a probe and a decode function, and nothing else. Basis KTX2 is the exception: its blocks go from one compressed format to another, so it takes its own short path ([KTX2](#ktx2)).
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
- **It uses WebCodecs' `ImageDecoder`,** which decodes off the main thread in both browsers. `createImageBitmap` still decodes on Firefox's ([web.md](../notes/web.md)).
- **The path depends on the image alone,** whatever the target. The browser gets PNG, JPEG, WebP and JPEG XL that are opaque, of 8 bits per channel or fewer, upright, whole, and no more than 16384 pixels a side, since Chromium fails somewhere above that. Turned images go to Rust because the browsers disagree about them, and neither turns a WebP or says that it should be ([web.md](../notes/web.md)). Files are checked to be whole first, because Firefox decodes what there is of one that's cut short.
- **Only opaque images,** because both browsers premultiply translucent ones in sRGB-encoded space, and the framebuffer is linear. Blended there, that's up to 73 steps in 255 off, and undoing it first still leaves up to 10 at low alpha.
- **Whatever the browser refuses goes to the Rust decoder,** with a warning in the log if it's more than a format the browser doesn't have. So it never decides whether an image loads, and a damaged file nearly always gives the same error as natively. The exception is a PNG with a wrong checksum, which Firefox decodes anyway.
- **The caps count the Rust decoder either way,** since the browser may refuse an image that it then has to decode. So a load that passes them does in every browser, and `load` checks them once.
- **GEEB's decoders take turns,** first come first served, one load at a time on web and natively one for each core but one. A load holds its turn from before its texture is allocated until it's decoded, so memory stays near what one load takes however many are waiting. Nothing is slower for it, since the loads share the same threads, and the first ones finish much sooner: 16 WebPs of 2048² peak at 77 MiB in Chromium rather than 558, in the same time, with the first ready 7 to 11 times sooner. File reads and the browser's decodes take no turn, because those do overlap. The cost is that a large image holds up the small ones behind it. Only a streamed texture's larger levels are treated differently ([KTX2](#ktx2)): they let everyone else go first, and have turns that cover their reads too.
- **Reads from the browser share 128 MiB,** counted in the bytes of the textures being read, whose sizes are exact by then. They're first come first served, and a texture over the whole budget is read alone. Reads do gain from overlapping, so one at a time would take twice as long, but more than this was no faster for textures up to 4096²: 12 of them take 750 ms and 300 MiB, against 744 and 833 with no limit. Larger ones take about half as long again, and are rare enough.
- **Lossy colour differs a little** where Chromium decodes JPEG and WebP with subsampled colour, by up to 10 in 255 and about 1 on average. Everything else is exact or within 1. It's accepted, and exact values are what the setting is for.
- **The browser path uses the same stages.** A browser decode keeps its frame until the load's last step, once GEEB's own decodes are done and their turn is let go, and that passes the rows of each `copyTo` band through convert, place and write. Bands are in the frame's own format where that's packed 8-bit RGB, since Firefox converts the whole frame for every band otherwise, and in RGBA8 where it's YUV. Eight are copied before waiting for any, because a wait can take a frame however short the copy was.
- **Its frames sit in a thread-local registry,** keyed by a `Send` id, since a `VideoFrame` isn't `Send` and jobs and their results are. The registry carries promises too: a browser task watches each and wakes the job through its key. The browser's calls are made inside the job, so their blocking copies count against its slice. `ImageDecoder` is bound by GEEB's own externs, in one file, which keeps the crate on `forbid(unsafe_code)` and off web-sys's unstable cfg.
- **A load gives plain bytes,** so nothing is left to wait for when they're uploaded. On web that means the copy out of the browser is the load's last step. Packs mix both paths freely, and if every image is in the browser, wasm's memory isn't touched until that copy. Dropping the load closes its frames. Uploading a frame straight to the GPU would skip the copy for a plain load of one image, but Firefox can't do it yet ([web.md](../notes/web.md)).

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
- **Alpha is never converted,** since dividing by a low alpha loses colour. The cart asks for straight alpha (the default), premultiplied, or either, any other is an error, and the texture data reports which it is. An opaque texture is both, unless its colour was premultiplied by an alpha the mapping drops, which still counts as premultiplied. An OpenEXR file with an alpha channel has to be asked for even when it's opaque, since its header can't tell.
- **Premultiplied colour only goes with its own image's alpha.** Combining it with another image's colour or alpha is an error, whatever the cart asked for. Where the mapping gives the texture a constant alpha instead, it only has to match how the other colour was stored, so premultiplied and opaque images pack together. Images read only for their alpha don't count, and straight colour can take its alpha from anywhere. The browser isn't affected, since it only gets opaque images.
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
- **Dimensions are checked on the texture, not the image.** A sheet that's cut into layers can be far larger than any texture as long as the layers aren't, and the layers are known before anything is decoded. A PNG's pixels can't come to more than 2 GiB, though, which is `png`'s limit on web and kept natively to match ([png.md](../apis/png.md)).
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
  - **The transient one:** what decoding an image takes on top of its file and the texture, until it's done. The probe estimates it from the header, and the estimates were checked against real peaks. PNG, baseline JPEG, OpenEXR, Radiance, and KTX2 of pixels or UASTC need a row or a block, however large the image. ETC1S needs 4 bytes a block for each of its slices, and a copy of each layer or face but the first, one at a time. WebP and JPEG XL are decoded whole, and progressive or multi-scan JPEG keeps all its coefficients, so theirs count in full even for one tile, which makes them a poor choice for large sheets.
  - **Zstandard counts by its window,** up to the level's size, since that's what the decoder keeps to refer back to. The file chooses it: usually 8 MiB or less, but 128 at the highest settings. A window larger than the level is brought down before unpacking, so a small file can't unpack into gigabytes.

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
- **The texture comes out one layer after another,** whatever the file looked like, as wgpu wants it, so the cart gets a legal size, and layers that upload together. The writer does it as it goes, putting each tile's piece of a row into that tile's layer, so it costs shorter copies rather than another pass. A cube's grid is the same thing with six tiles.
- **Uploading tiles from a flat sheet was measured and turned down.** No single wgpu call describes a grid, since layers are always whole blocks of rows apart, and one `write_texture` per tile is slow on web: 226 ms of blocked page in Chromium for a 4096² sheet of 256 tiles, against 5 ms for split layers in one call. Copying each tile out of one GPU buffer is as fast, but needs rows padded to 256 bytes and a sheet within the buffer size limit. It's the fallback if splitting causes trouble.
- **KTX2 can hold several images,** an array's layers, a cube's faces or a 3D texture's slices. They're stored the same way, one after another in each level, so probe reports only how many there are, and the target decides what they become: six square ones load as a cube, an array or a 3D texture. Mips are the exception ([Mips](#mips)).
- **Every other format holds one image,** so a cube target goes by its shape: a strip of six square faces (6:1 or 1:6), or a 3:2 or 2:3 grid of them read row by row, in WebGPU's face order (+X, −X, +Y, −Y, +Z, −Z). The shape alone never makes an image a cube, since 3:2 is a common photo shape. A 1D target takes an image of any shape, read row after row.
- **No gutters or spacing between tiles,** to add if a sheet needs them. **Cross-shaped cubemaps** (4×3 with empty tiles) are to consider later.
- **1D textures** have a single mip level in WebGPU, so upload never generates mips for them.
- **Packed images have to be the same size** once upright, and give the same number of mip levels. The same target then cuts them all into the same grid.

## Upload

- **`TextureUpload` takes the pixels and sends them a part at a time:** `write_next` uploads up to so many bytes, and gives the texture once it's all there. The cart calls it once a frame. It's in `geeb-util-wgpu`, and takes any packed data. `TextureLoad::into_upload` makes one from a load.
- **It goes from the end of the data to the front,** so the smallest mip levels arrive first. `ready_view` is of the levels that are all there, which is a blurry version until the largest is. A view can't grow, so the cart takes another when `ready_levels` changes, and rebuilds its bind group. A texture with one level has nothing to show early.
- **It owns the data, and frees it as it goes.** Borrowing it would tie the cart to it for several frames. Cutting a vector short from its end moves nothing, checked natively on Linux and in wasm, where the memory is free for the next load though the total never shrinks.
- **Larger levels can come later,** through a channel (`TextureUpload::with_later_levels`), as `load_streamed` sends them. The upload starts with the smallest levels, and takes each one as it needs it. It waits without holding up others in a queue, and leaves it if the load stops.
- **By bytes, not by levels,** since the largest level is three quarters of the texture. 2 MiB a frame is a good start ([web.md](../notes/web.md), "Loading textures"). A call writes at least a row, or a row of blocks. Whole layers go together where they fit, since a write for each is slow: 10.4 ms for 16 layers of 512² in Chrome, as wgpu's `create_texture_with_data` does it, against 1.8 with one for each level.
- **The data's length says how many levels it holds,** and the texture can have more, which is how generated ones will fit in.
- **How it's bound comes from the descriptor's `texture_binding_view_dimension`,** which wgpu otherwise ignores on every device GEEB runs on. Without it, wgpu takes a cubemap for an array, and an array of one layer for a plain texture.
- **`TextureUploadQueue` shares a budget between many,** and makes the writes itself. `push` takes an upload with a key and a priority, and `write_next`, once a frame, gives back each key that has a new mip level, with a view of what's there, for the cart to bind.
  - **Every texture gets its levels up to 512² before any gets a larger one,** late arrivals included. Within those, whichever is closest to its next level goes first, so they all start as a blur. A texture whose smallest level is larger gets that one too, since it's blank without it.
  - **The larger levels go by priority,** then by whichever is closest. A cart can set the priority from how large a texture is on the screen; it's fixed once pushed, for now.
  - **`has_bases` says when every texture pushed so far has its first stage,** such as to end a loading screen on.
  - **The budget is a rate times `dt`,** so uploads take the same share of the time at any refresh rate. What limits it is the thread that makes the write, which copies the data to where the GPU can read it, on some GPUs across the bus already: 480 MiB a second natively is about 5% of the thread, and 120 on web is 8% in Firefox. The time isn't measured instead, since Chromium does much of the work in another process.
  - **Each write is charged a fixed overhead on top of its bytes,** 128 KiB natively and 16 on web, since a small level costs about 11 µs whatever its size. A frame longer than 34 ms gets that much's budget, so a hitch doesn't cause another, and what a frame goes over by, or can't fit a row into, is carried to the next. A frame's first write can be as large as the overhead, so a rate too low to cover it isn't spent on overhead alone.
  - **On web a call never uploads more than 8 MiB,** nor does `TextureUpload`'s, whatever it's asked for, since Firefox can lose the device over too much in one frame ([web.md](../notes/web.md), "Loading textures"). So a large texture takes several calls there.
  - **Packing the small levels into one buffer was measured and left out.** 800 of them take 2 to 4 ms that way against about 9 as separate writes, which the queue spreads over frames anyway.
  - **What's waiting stays in memory,** and a whole load holds every level, so a cart with a lot to load goes by `bytes_left` before starting more. That counts a streamed texture's larger levels once they're loaded, and not before. The queue doesn't manage what stays on the GPU.

## Mips

- **Mips come from the file, or from the GPU after the upload,** which arrives with B8. The pipeline never generates them.
- **One buffer holds every level,** tightly packed, largest first, a cube's faces together within each level. That's wgpu's `MipMajor` order. The texture's byte cap covers the whole chain.
- **Of the decoded formats, only OpenEXR, in tiled files, and KTX2 of plain pixels can hold mips.** A 2D load takes them all, each block placed by its level. Where the file's levels don't match a wgpu mip chain (sizes rounded up, or separate levels for each axis, a ripmap), the load takes the full-size level alone, with a warning. Other targets are below. Packed sources must have the same levels.
- **A target takes a file's mips only if it has the same structure,** and otherwise the full-size level alone, with a warning. A 3D texture's depth halves with each level and layers stay the same, so neither can use the other's. Tiles cut from a sheet can't use the sheet's, which blend them together, but tiles that stay inside a stored layer, as in a voxel atlas, keep theirs. A 1D texture only has one level.
- **Mips in separate files** are the cart's to load, writing each level into wgpu itself. A cart that wants mips built on the CPU reads the texture and builds them itself.
- **KTX2's level sizes are checked at probe.** The file states each level's size in bytes, unpacked if it's packed, and it has to be what the format and dimensions come to. ETC1S has no fixed size, so transcoding finds out.
- **KTX2 brings its levels.** All of them are transcoded to the same target, largest first, which is the order the texture holds them in. A level's size is rounded up to whole blocks, so a 2×2 level of a 4×4-block format is one block.
- **A `levelCount` of 0 loads as one level.** In KTX2 it asks for a generated chain, but whether to generate mips is the cart's decision, so the request is ignored.

## KTX2

- **Its code is one module,** `crate::ktx2`: the probe, reading and unpacking a level, and the two decoders, for plain pixels and for Basis. The loads around it, and what a texture may be, stay with every other format's.
- **Its own request and path, with nothing composed.** It's `load_compressed`, which takes one file and gives the same `TextureLoad` as `load`. They're for compressed textures in general, so other containers, such as DDS or raw Basis files, can join later. Probe, the limits and the texture data are shared with the pipeline: probe reports either pixels or a kind of Basis, and each load rejects the other's files before decoding. Then the target is picked, and the blocks are transcoded into their place in the buffer. There's no convert step, so these files can't be sources of a pack.
- **UASTC goes in bands,** of up to 16 block rows and 8192 blocks, with a yield after each: 2 to 4 ms on web. Its levels are unpacked as the bands need them, a Zstandard block at a time, as those of plain pixels are. basisu has no call for part of an image, so each band is given to it as a small KTX2 file ([basisu.md](../apis/basisu.md)).
- **Every compressed load opens its file first,** which finds out what's in it and what texture it makes, and then loads levels from it. A whole load opens it by reading all of it, and loads every level at once. The opened file is private for now. It's also what a queue would need to ask for the level it wants next, so that one policy orders loads and uploads.
- **`with_max_side` leaves out the levels over a size,** for a quality setting or a device with a low limit. The cart asks for it, per texture, and nothing is ever made smaller without that. It's a size rather than a number of levels to skip, so that small textures keep theirs, and each one's cost has a bound. The largest level that fits is used if it's a whole number of blocks, or else the smallest that is.
- **`load_streamed` hands a texture over early,** for the same request as `load_compressed`: the levels up to 512² come first, as one piece, and then each larger one on its own.
  - **Three kinds of read:** the first 16 KiB, which is kept in place of the file, and holds everything in it but its levels (at its highest quality, ETC1S's codebooks take about 40, and it's read again); the base, 6% of a 2048² file; and each larger level when its turn comes. So a file is never held whole.
  - **Bases go ahead of larger levels, whichever load they're from.** Larger ones take a late decode turn, behind loads that ask after them, and only a few are read and decoded at a time.
  - **Neither `ktx2` nor `basisu` takes part of a file,** so the levels that were read go into a small file with the original's header, as if it had never had any others. ETC1S keeps its codebooks in the start, with a description of each image, which is cut down to match.
  - **It returns a stream and the future to spawn,** which `spawn_detached` takes as they are, so the stream is all a cart holds. It gives the texture, or an error, which can also come after the texture. Each texture is a job of its own: a job costs next to nothing beside a transcode, and one job would load its textures one after another. The future owns what it needs, so the path is copied, and the files are never held. A load that fails after its base leaves the texture with what it has.
  - **`load_streamed_or` takes a fallback,** as `load_compressed_or` does, and hands all of it over as the base. Only a file that's missing when it's opened is passed over. One that goes away after its base is an error, or the texture would be replaced by another.
  - **It stops by itself,** which is what lets it run without a handle: when the stream is dropped before the texture has arrived, when the texture or its upload is dropped after that, and when the cart exits. It looks before each read and each decode, so leaving a level with many textures on their way costs little.
  - **Basis only, for now.** The request asks for channels, so plain pixels could come later, though `Rg` would then mean red and green rather than red and alpha. PNG and the rest hold no mips, and OpenEXR's are too rare to be worth it.
  - **A file that changes between reads is an error,** if its length shows it.
- **ETC1S goes an image at a time,** since its stream can't be split, with a yield after each layer or face. A 2048² level takes 8 to 17 ms on web in one go. basisu writes a level's first image in place, and the rest come back in their own allocation and are copied in.
- **It's the format to ship,** where the pipeline is for working files: an artist keeps separate images, packed at load, and a build turns them into KTX2 with their mips. Packed data maps want UASTC, since ETC1S stores one brightness for a pixel's three channels.
- **`load_compressed_or` takes a fallback,** a request for `load`, so a cart can describe a texture once and load whichever files are there, the compressed one or the working ones. It moves on only when the file is missing, never when it's damaged or unsupported, or its path is only wrong in its case, which would hide a broken build. Both requests are checked first, and have to make the same kind of texture, so that a mistake in the fallback shows on every machine. A log line says when the fallback is used, since a stale compressed file hides newer working ones. The working files rarely have mips, and on web a missing file costs a request.
- **Only Basis-encoded KTX2.** A file of plain pixels, as toktx writes without `--encode`, loads through the pipeline instead, like any other image. There its levels can be plain or packed with Zstandard or zlib, and are unpacked as their rows are read. Only what the packing refers back to is kept, 32 KiB for zlib and the frame's window for Zstandard, which the transient cap covers. Zstandard fills its window a block at a time, yielding between, before it gives the first row. Checksums are checked where the file has them. A block-compressed file without Basis is an error on either path.
- **The cart asks for channels, not formats:** `R`, `Rg`, `Rgba` or `RgbaSrgb`, named like wgpu's formats without the bit depth and sample type. There's no RGB, as in `load`'s formats: an opaque file under `Rgba` gets the same format. The device's texture-compression features decide which formats exist (GEEB requests every one the adapter offers), so one request works on desktop, Android and web. The texture data reports the format picked.
- **The transfer function works as it does in `load`:** it's reported, and a cart that asks for one gets an error from a file that says otherwise. It never changes which format is picked.
- **Alpha comes from the file.** BC1 and ETC2 RGB8 take only opaque output, since Basis writes no alpha into them. An opaque file uses them under `Rgba`, since they sample alpha as 1.
- **UASTC to BC7 and BC5 is the main path,** for colour and for two-channel data such as normal maps.
- **One format for each family.** WebGPU promises every adapter BC, or both ETC2 and ASTC, so there's one format for each, and no uncompressed fallback. BC wins where a device has both. `RgbaSrgb` takes the sRGB variants, and the rest are unsigned:

  | Request | File | BC | ETC2 and ASTC |
  |---|---|---|---|
  | `R` | ETC1S, UASTC | BC4 | EAC R11 |
  | `Rg` | ETC1S, UASTC | BC5 | EAC RG11 |
  | `Rgba`, `RgbaSrgb` | UASTC | BC7 | ASTC 4x4 |
  | `Rgba`, `RgbaSrgb` | ETC1S, opaque | BC1 | ETC2 RGB8 |
  | `Rgba`, `RgbaSrgb` | ETC1S, two slices | BC3 | ETC2 RGBA8 |
  | `Rgba` | UASTC HDR | BC6H | RGB9E5 |

  An ETC1S file's second slice is alpha, or Y in a file labelled as two-channel, which would be lost if it counted as opaque. A device with neither family turned on is an error.
- **ETC1S prefers BC1, BC3 and ETC2** because it maps almost directly onto them: BC1 transcodes 5× faster than BC7, ETC1S is a subset of ETC1 so ETC2 is close to a copy, and ETC1S's quality is the limit anyway. They're also 8 bytes per block without alpha, against 16 for BC7 and ASTC. UASTC maps directly onto BC7 and ASTC ([basisu.md](../apis/basisu.md)).
- **The device's formats come from the device capabilities** ([Limits](#limits)).
- **`Rg` reads the file's R and A,** Basis's two-channel convention: the file holds X in RGB and Y in A, as basisu's `-separate_rg_to_color_alpha` and toktx's `--normal_mode` write it. BC5 and EAC RG11 put them in R and G. ASTC keeps the file's layout, so `Rg` never uses it. A file with nothing in alpha gives a warning, since Y would be 1 everywhere. A wrong layout inside RGBA can't be told apart: basisu's tool labels a two-channel file as plain RGBA.
- **UASTC HDR:** WebGPU has no ASTC HDR, so devices without BC get RGB9E5, which every device has: 4 bytes per pixel, against BC6H's 1. Neither has alpha, but nor do these files, and both sample it as 1. RGB9E5 shares one exponent across R, G and B, so its brightest channel keeps 9 bits and dimmer ones lose a bit per halving, less than UASTC HDR and BC6H already lose. The other requests are an error: sRGB means nothing for floats, and Basis has no one- or two-channel HDR targets.
- **The base size has to be a multiple of 4,** which wgpu and WebGPU require of block-compressed textures. Any other is an error, HDR included, so a file fails on every device or none. Smaller mip levels are rounded up to whole blocks.
- **2D, 2D array and cube.** The request says which, in a type of its own, so nothing else can be asked for. A file holds an array's layers and a cube's faces the same way, one image after another in each level, so they're one loop, and faces are in WebGPU's order. Six square layers load as a cubemap, and a cubemap's file as an array of six layers, as they do in `load`. An array of cubes loads as a 2D array with six layers for each, which is how wgpu holds one, and asking for it as a cubemap is an error. A 3D texture is always an error, which the probe gives, since past it the slices would pass for an array's layers. A flat grid of compressed tiles would need every tile block-aligned at every mip level.
- **A file that isn't stored top row first and left to right is an error,** which says to export it that way. Blocks can't be turned without decoding them, and ignoring it would load the texture upside down or mirrored.
- **An ETC1S video is an error,** as any animation is. The probe knows it by its `KTXanimData` key, and basisu by its frames' flags if that's missing.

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
