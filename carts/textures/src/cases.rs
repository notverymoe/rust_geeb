//! What the run loads, and what should come of it.

use geeb_textures::{CompressedFormat, CompressedTarget, Format, Target, TexMapRgba, Tiling};

const SRGB: Format = Format::Rgba8UnormSrgb(TexMapRgba::RGBA);
const HALF: Format = Format::Rgba16Float(TexMapRgba::RGBA);

/// What's wrong with a file of 40000 pixels a side.
const HUGE: Expected = Expected::Error("it makes a 2D texture of 40000×40000×1, and the limit is");

/// One thing the run tries.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Case {
    /// The file's name in `data/`.
    pub(crate) file: &'static str,

    /// What it's loaded as.
    pub(crate) request: Request,

    /// What should happen.
    pub(crate) expected: Expected,
}

/// What a file is loaded as.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Request {
    /// Pixels, through [`geeb_textures::load`].
    Pixels {
        target: Target,
        format: Format,

        /// Whether the browser may decode it.
        in_browser: bool,
    },

    /// Blocks, through [`geeb_textures::load_compressed`].
    Compressed {
        target: CompressedTarget,
        format: CompressedFormat,

        /// Whether it's loaded as if the device had no BC, as phones don't.
        without_bc: bool,
    },
}

/// What should come of a load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Expected {
    /// It makes a texture of this size.
    Texture([u32; 3]),

    /// It fails, with an error that says this.
    Error(&'static str),

    /// It fails, or a browser that doesn't notice the damage makes a texture. Firefox doesn't check a PNG's checksums.
    ErrorOrTexture(&'static str),

    /// It's dropped part-way, and its job goes.
    Dropped,
}

impl Case {
    /// Returns the case's name for the log, which says who decodes it where that's a choice.
    pub(crate) fn name(&self) -> String {
        let decoder = match self.request {
            Request::Pixels { in_browser: true, .. } if IS_WEB => " (browser)",
            _ => "",
        };
        let family =
            if matches!(self.request, Request::Compressed { without_bc: true, .. }) { ", without BC" } else { "" };
        let dropped = if self.expected == Expected::Dropped { ", dropped" } else { "" };
        format!("{}{decoder}{family}{dropped}", self.file)
    }
}

/// Whether this is a web build, where the browser can decode some of the files.
const IS_WEB: bool = cfg!(all(target_family = "wasm", target_os = "unknown"));

/// Returns every case, in the order they're run. On web, a file the browser can take is loaded both ways, one after the
/// other.
pub(crate) fn all() -> Vec<Case> {
    let mut cases = Vec::new();

    for (file, side) in [
        ("png-256.png", 256),
        ("png-512.png", 512),
        ("png-1024.png", 1024),
        ("png-2048.png", 2048),
        ("jpeg-1024.jpg", 1024),
        ("jpeg-2048.jpg", 2048),
        ("webp-1024.webp", 1024),
        ("webp-2048.webp", 2048),
        ("jxl-1024.jxl", 1024),
        ("jxl-2048.jxl", 2048),
    ] {
        both_ways(&mut cases, file, Target::D2, Expected::Texture([side, side, 1]));
    }
    let sheet = Target::D2Array(Tiling::tiles_of_size(512, 512));
    both_ways(&mut cases, "png-sheet-2048.png", sheet, Expected::Texture([512, 512, 16]));

    // The browser is never given these.
    for (file, side) in [
        ("png-alpha-1024.png", 1024),
        ("png-alpha-2048.png", 2048),
        ("webp-alpha-1024.webp", 1024),
        ("webp-alpha-2048.webp", 2048),
        ("jxl-alpha-1024.jxl", 1024),
        ("jxl-alpha-2048.jxl", 2048),
        ("pixels-zstd-2048.ktx2", 2048),
        ("pixels-zlib-2048.ktx2", 2048),
    ] {
        cases.push(pixels(file, Target::D2, SRGB, false, Expected::Texture([side, side, 1])));
    }
    for (file, side) in
        [("jxl-hdr-1024.jxl", 1024), ("jxl-hdr-2048.jxl", 2048), ("exr-2048.exr", 2048), ("radiance-2048.hdr", 2048)]
    {
        cases.push(pixels(file, Target::D2, HALF, false, Expected::Texture([side, side, 1])));
    }

    let (d2, colour) = (CompressedTarget::D2, CompressedFormat::RgbaSrgb);
    for (file, side) in [
        ("uastc-512.ktx2", 512),
        ("uastc-1024.ktx2", 1024),
        ("uastc-2048.ktx2", 2048),
        ("uastc-alpha-2048.ktx2", 2048),
        ("etc1s-512.ktx2", 512),
        ("etc1s-1024.ktx2", 1024),
        ("etc1s-2048.ktx2", 2048),
        ("etc1s-alpha-2048.ktx2", 2048),
    ] {
        cases.push(compressed(file, d2, colour, Expected::Texture([side, side, 1])));
    }
    cases.push(compressed("uastc-normal-1024.ktx2", d2, CompressedFormat::Rg, Expected::Texture([1024, 1024, 1])));
    cases.push(compressed("uastc-hdr-1024.ktx2", d2, CompressedFormat::Rgba, Expected::Texture([1024, 1024, 1])));
    // This one's other format is `Rgb9e5Ufloat`, which every device takes, so it can be shown here too.
    let without_bc = Request::Compressed { target: d2, format: CompressedFormat::Rgba, without_bc: true };
    let expected = Expected::Texture([1024, 1024, 1]);
    cases.push(Case { file: "uastc-hdr-1024.ktx2", request: without_bc, expected });
    for (array, cube, cube_array) in [
        ("uastc-array.ktx2", "uastc-cube.ktx2", "uastc-cube-array.ktx2"),
        ("etc1s-array.ktx2", "etc1s-cube.ktx2", "etc1s-cube-array.ktx2"),
    ] {
        let d2_array = CompressedTarget::D2Array;
        cases.push(compressed(array, d2_array, colour, Expected::Texture([512, 512, 8])));
        cases.push(compressed(cube, CompressedTarget::Cubemap, colour, Expected::Texture([512, 512, 6])));
        cases.push(compressed(cube_array, d2_array, colour, Expected::Texture([256, 256, 12])));
        let not_a_cubemap = Expected::Error("a compressed cubemap takes six square images");
        cases.push(compressed(cube_array, CompressedTarget::Cubemap, colour, not_a_cubemap));
    }

    both_ways(&mut cases, "png-cut-short.png", Target::D2, Expected::Error("is damaged"));
    if IS_WEB {
        cases.push(pixels("png-damaged.png", Target::D2, SRGB, true, Expected::ErrorOrTexture("is damaged")));
    }
    cases.push(pixels("png-damaged.png", Target::D2, SRGB, false, Expected::Error("is damaged")));
    // More than wasm's memory could hold, which can't change what the error says.
    for file in ["png-huge.png", "jpeg-huge.jpg", "jxl-huge.jxl"] {
        cases.push(pixels(file, Target::D2, SRGB, true, HUGE));
    }
    for file in ["exr-huge.exr", "radiance-huge.hdr"] {
        cases.push(pixels(file, Target::D2, HALF, false, HUGE));
    }
    cases.push(pixels("missing.png", Target::D2, SRGB, true, Expected::Error("missing.png")));
    cases.push(compressed("uastc-cut-short.ktx2", d2, colour, Expected::Error("is damaged")));

    both_ways(&mut cases, "png-2048.png", Target::D2, Expected::Dropped);
    both_ways(&mut cases, "jxl-2048.jxl", Target::D2, Expected::Dropped);
    cases.push(compressed("uastc-2048.ktx2", d2, colour, Expected::Dropped));
    cases
}

/// Adds a load of an opaque image, and on web, a second with GEEB's own decoder.
fn both_ways(cases: &mut Vec<Case>, file: &'static str, target: Target, expected: Expected) {
    cases.push(pixels(file, target, SRGB, true, expected));
    if IS_WEB {
        cases.push(pixels(file, target, SRGB, false, expected));
    }
}

const fn pixels(file: &'static str, target: Target, format: Format, in_browser: bool, expected: Expected) -> Case {
    Case { file, request: Request::Pixels { target, format, in_browser }, expected }
}

const fn compressed(
    file: &'static str,
    target: CompressedTarget,
    format: CompressedFormat,
    expected: Expected,
) -> Case {
    Case { file, request: Request::Compressed { target, format, without_bc: false }, expected }
}
