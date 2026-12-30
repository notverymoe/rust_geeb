//! What several modules' tests share: limits, ways to run a load, and the files they load.

use std::{
    path::PathBuf,
    pin::pin,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use geeb_core_files::{DirBaseNative, Files, FilesIdentity, FilesSettings, poll_once};

use crate::{
    decode::placement::Placement,
    error::{ImageError, TextureLoadError, UnsupportedReason},
    limits::{CompressionSupport, Limits},
    load::{Format, ImageSource, ImageSources},
    probe::Orientation,
};

/// The default limits on bytes, and none on dimensions.
pub(crate) const UNLIMITED: Limits = Limits {
    max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
    max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
    max_texture_array_layers: None,
    max_texture_dimension_1d: None,
    max_texture_dimension_2d: None,
    max_texture_dimension_3d: None,
    compressed_formats: CompressionSupport::empty(),
};

/// The same, on a device with BC.
pub(crate) const UNLIMITED_BC: Limits = Limits { compressed_formats: CompressionSupport::BC, ..UNLIMITED };

/// WebGPU's default limits.
pub(crate) const WEBGPU_LIMITS: Limits = Limits {
    max_texture_array_layers: Some(256),
    max_texture_dimension_1d: Some(8192),
    max_texture_dimension_2d: Some(8192),
    max_texture_dimension_3d: Some(2048),
    ..UNLIMITED
};

/// Every orientation, in the order Exif numbers them, from 1.
pub(crate) const ORIENTATIONS: [Orientation; 8] = [
    Orientation::Upright,
    Orientation::FlipX,
    Orientation::Rotate180,
    Orientation::FlipY,
    Orientation::Transpose,
    Orientation::Rotate90,
    Orientation::Transverse,
    Orientation::Rotate270,
];

/// Returns one of the Basis test files, or one of the textures they should make.
#[cfg(feature = "ktx2")]
macro_rules! basis_file {
    ($name:expr) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/test_data/basis/", $name)).as_slice()
    };
}
#[cfg(feature = "ktx2")]
pub(crate) use basis_file;

/// Polls a future until it's done. A decode yields whenever its time is up, and a load waits for its files as well.
pub(crate) fn finish<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let started = Instant::now();
    loop {
        if let Some(output) = poll_once(future.as_mut()) {
            return output;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "it's stuck");
        std::thread::yield_now();
    }
}

/// Returns the texture `decode` makes of a flat, upright image of this size.
pub(crate) fn decoded(
    size: [u32; 2],
    format: Format,
    decode: impl AsyncFnOnce(&mut [u8], Placement) -> Result<(), ImageError>,
) -> Result<Vec<u8>, ImageError> {
    let mut texture = vec![0; (size[0] * size[1] * format.pixel_bytes()) as usize];
    let placement = Placement::new(Orientation::Upright, size, size, 1, format.pixel_bytes());
    finish(decode(&mut texture, placement))?;
    Ok(texture)
}

/// Returns which image a load failed for, and why it's unsupported.
#[track_caller]
pub(crate) fn unsupported<T>(result: Result<T, TextureLoadError>) -> (usize, UnsupportedReason) {
    match result {
        Err(TextureLoadError::Unsupported { image, reason }) => (image.index, reason),
        Err(error) => panic!("{error:?}"),
        Ok(_) => panic!("it's supported"),
    }
}

/// Returns this many images with nothing in them, for code that only names them in errors.
pub(crate) fn empty_sources(count: usize) -> ImageSources<'static> {
    ImageSources::try_new(&vec![ImageSource::Bytes(&[]); count]).expect("a pack has 1 to 4 images")
}

/// Reads bytes as `f32`.
pub(crate) fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
}

/// A `/data/` directory, removed on drop.
pub(crate) struct Data(PathBuf);

impl Data {
    /// Creates one with these files in it.
    pub(crate) fn new(files: &[(&str, &[u8])]) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("geeb-textures-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).expect("the directory is created");
        for (file, bytes) in files {
            std::fs::write(dir.join(file), bytes).expect("the file is written");
        }
        Self(dir)
    }

    /// Returns where one of its files is outside the cart.
    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    /// Returns the cart's files, with this as `/data/`. They have to outlive a load that's lent them.
    pub(crate) fn files(&self) -> Files {
        let identity =
            FilesIdentity { qualifier: String::new(), organization: String::new(), application: "test".to_owned() };
        let mut settings = FilesSettings::default();
        settings.on_native.data_base = DirBaseNative::Absolute;
        settings.on_native.data_dir.clone_from(&self.0);
        Files::new(&identity, settings).expect("the directories can be worked out")
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Returns a PNG of these packed pixels.
#[cfg(feature = "png")]
pub(crate) fn png(size: [u32; 2], color: png::ColorType, depth: png::BitDepth, pixels: &[u8]) -> Vec<u8> {
    png_with(size, color, depth, pixels, |_| {}, &[])
}

/// The same, with `set_up` changing its settings, and these chunks before its pixels.
#[cfg(feature = "png")]
pub(crate) fn png_with(
    [width, height]: [u32; 2],
    color: png::ColorType,
    depth: png::BitDepth,
    pixels: &[u8],
    set_up: impl FnOnce(&mut png::Encoder<'_, &mut Vec<u8>>),
    chunks: &[(png::chunk::ChunkType, Vec<u8>)],
) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    set_up(&mut encoder);
    let mut writer = encoder.write_header().expect("the settings are valid");
    for (kind, data) in chunks {
        writer.write_chunk(*kind, data).expect("the chunk is written");
    }
    writer.write_image_data(pixels).expect("the pixels fit");
    writer.finish().expect("the file is written");
    file
}

/// Returns a JPEG segment: its marker, its length, which counts itself, and its data.
#[cfg(feature = "jpeg")]
pub(crate) fn jpeg_segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len() + 2).expect("the segment is small");
    [[0xFF, marker].as_slice(), &length.to_be_bytes(), data].concat()
}

/// Returns a baseline JPEG's frame and scan headers.
#[cfg(feature = "jpeg")]
pub(crate) fn jpeg_headers([width, height]: [u16; 2], components: u8) -> [Vec<u8>; 2] {
    let mut frame = [[8].as_slice(), &height.to_be_bytes(), &width.to_be_bytes(), &[components]].concat();
    let mut scan = vec![components];
    for id in 1..=components {
        frame.extend([id, 0x11, 0]);
        scan.extend([id, 0]);
    }
    scan.extend([0, 63, 0]);
    [jpeg_segment(0xC0, &frame), jpeg_segment(0xDA, &scan)]
}

/// Returns a JPEG XL codestream in a container, after a box of this name and data.
#[cfg(feature = "jxl")]
pub(crate) fn jxl_container(name: &str, data: &[u8], codestream: &[u8]) -> Vec<u8> {
    let boxes =
        [("JXL ", b"\x0d\x0a\x87\x0a".as_slice()), ("ftyp", b"jxl \0\0\0\0jxl "), (name, data), ("jxlc", codestream)];
    boxes
        .iter()
        .flat_map(|(name, data)| [&(data.len() as u32 + 8).to_be_bytes(), name.as_bytes(), data].concat())
        .collect()
}

/// Returns an `OpenEXR` file of these channels.
#[cfg(feature = "exr")]
pub(crate) fn exr(
    size: (usize, usize),
    encoding: exr::image::Encoding,
    channels: Vec<(&str, exr::image::Levels<exr::image::FlatSamples>)>,
) -> Vec<u8> {
    use exr::image::{AnyChannel, AnyChannels, Image, write::WritableImage};

    let channels = channels.into_iter().map(|(name, levels)| AnyChannel::new(name, levels)).collect();
    let mut file = std::io::Cursor::new(Vec::new());
    let image = Image::from_encoded_channels(size, encoding, AnyChannels::sort(channels));
    image.write().non_parallel().to_buffered(&mut file).expect("the image is valid");
    file.into_inner()
}
