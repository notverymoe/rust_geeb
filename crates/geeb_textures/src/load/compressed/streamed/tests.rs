use std::{
    path::PathBuf,
    pin::pin,
    sync::mpsc,
    time::{Duration, Instant},
};

use geeb_core_files::{DirBaseNative, FilesError, FilesIdentity, FilesSettings, path::Path, poll_once};

use super::*;
use crate::{
    error::{InvalidRequestReason, UnsupportedReason},
    ktx2::{part::FileStart, testing::RGBA8},
    limits::{CompressionSupport, Limits},
    load::{
        CompressedFormat, CompressedTarget, Format, ImageSource, TexMapRgba, TextureLoadDescriptor,
        compressed::fallback::load_parts_or, load_compressed,
    },
    probe::ImageKind,
};

const LIMITS: Limits = Limits {
    max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
    max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
    max_texture_array_layers: None,
    max_texture_dimension_1d: None,
    max_texture_dimension_2d: None,
    max_texture_dimension_3d: None,
    compressed_formats: CompressionSupport::BC,
};

const D2: CompressedTarget = CompressedTarget::D2;
const D2_ARRAY: CompressedTarget = CompressedTarget::D2Array;

/// Returns one of the test files.
macro_rules! test_file {
    ($name:literal) => {
        include_bytes!(concat!("../../../../test_data/basis/", $name)).as_slice()
    };
}

/// Runs a future to its end.
fn run<T>(future: impl Future<Output = T>) -> T {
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

fn request(source: ImageSource<'_>, target: CompressedTarget) -> CompressedLoadDescriptor<'_> {
    CompressedLoadDescriptor::new(LIMITS, target, CompressedFormat::Rgba, source)
}

/// Streams a file to its end, and returns its base with the levels that came after, if it got that far.
fn streamed(
    files: Option<Files>,
    descriptor: CompressedLoadDescriptor<'_>,
) -> (Option<(StreamedTexture, Vec<Vec<u8>>)>, Result<(), TextureLoadError>) {
    let (mut stream, load) = load_streamed(files, descriptor);
    run(load);
    let (mut base, mut result) = (None, Ok(()));
    while let Some(given) = stream.try_next() {
        assert!(result.is_ok(), "nothing comes after an error");
        match given {
            Ok(texture) => assert!(base.replace(texture).is_none(), "there's one base"),
            Err(error) => result = Err(error),
        }
    }
    assert!(stream.is_finished());
    let base = base.map(|mut base| {
        // The channel only opens towards an upload, so this swaps it for one to look into.
        let (_, closed) = level_channel();
        let later = std::mem::replace(&mut base.later, closed).into_levels();
        (base, later)
    });
    (base, result)
}

/// Checks that a texture's parts are the whole one's.
fn check((base, later): (StreamedTexture, Vec<Vec<u8>>), whole: &TextureLoad) {
    assert_eq!((base.format, base.target, base.size), (whole.format, whole.target, whole.size));
    assert_eq!((base.mip_levels, base.alpha_mode), (whole.mip_levels, whole.alpha_mode));
    assert_eq!(base.transfer_function, whole.transfer_function);
    assert_eq!(later.len(), base.first_level as usize);
    // They come smallest first.
    let parts: Vec<u8> = later.into_iter().rev().flatten().chain(base.data).collect();
    assert!(parts == whole.data[..], "the blocks differ");
}

/// A UASTC file with every mip level, unpacked, whose blocks differ from each other.
fn uastc(side: u32) -> Vec<u8> {
    uastc_with_key_values(side, &[])
}

/// The same, with this for its key/value data.
fn uastc_with_key_values(side: u32, key_values: &[u8]) -> Vec<u8> {
    let small = test_file!("uastc-unpacked.ktx2");
    let start = FileStart::new(small, small.len() as u64).expect("it's valid");
    let blocks = &small[start.place(0..1).start as usize..start.place(0..1).end as usize];

    let levels = side.ilog2() + 1;
    let sections = {
        let place = |at: usize| u32::from_le_bytes(small[at..at + 4].try_into().expect("it's 4 bytes")) as usize;
        (small[place(48)..place(48) + place(52)].to_vec(), 80 + 24 * levels as usize)
    };
    let mut file = small[..80].to_vec();
    let mut set = |at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let key_values_start = (sections.1 + sections.0.len()) as u32;
    for (at, value) in [
        (20, side),
        (24, side),
        (40, levels),
        (48, sections.1 as u32),
        (56, key_values_start),
        (60, key_values.len() as u32),
    ] {
        set(at, value);
    }
    file.resize(sections.1, 0);
    file.extend(sections.0);
    file.extend(key_values);
    for level in (0..levels).rev() {
        file.resize(file.len().next_multiple_of(16), 0);
        let count = (side >> level).div_ceil(4).pow(2) as usize;
        let entry = [file.len(), count * 16, count * 16].map(|field| (field as u64).to_le_bytes()).concat();
        file[80 + 24 * level as usize..][..24].copy_from_slice(&entry);
        file.extend(blocks.as_chunks::<16>().0.iter().cycle().skip(level as usize).take(count).flatten());
    }
    file
}

/// The cart's files with one of them at `/data/file`, in a directory that's removed on drop.
struct Data(PathBuf);

impl Data {
    fn new(name: &str, file: &[u8]) -> Self {
        let dir = std::env::temp_dir().join(format!("geeb-textures-streamed-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("the directory is created");
        std::fs::write(dir.join("file"), file).expect("the file is written");
        Self(dir)
    }

    fn files(&self) -> Files {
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

#[test]
fn a_small_file_is_all_base() {
    for (file, target) in [
        (test_file!("etc1s-opaque.ktx2"), D2),
        (test_file!("etc1s-cube-array.ktx2"), D2_ARRAY),
        (test_file!("uastc-alpha.ktx2"), D2),
        (test_file!("uastc-cube.ktx2"), CompressedTarget::Cubemap),
        (test_file!("uastc-tall.ktx2"), D2),
        (test_file!("uastc-hdr.ktx2"), D2),
    ] {
        let whole = run(load_compressed(None, request(ImageSource::Bytes(file), target))).expect("it's valid");
        let (texture, result) = streamed(None, request(ImageSource::Bytes(file), target));
        result.expect("it's valid");
        let texture = texture.expect("it has a base");
        assert_eq!(texture.0.first_level, 0);
        check(texture, &whole);
    }
}

#[test]
fn larger_levels_come_one_at_a_time_after_the_base() {
    let file = uastc(2048);
    let whole = run(load_compressed(None, request(ImageSource::Bytes(&file), D2))).expect("it's valid");
    let data = Data::new("levels", &file);
    let files = data.files();
    for (files, source) in
        [(None, ImageSource::Bytes(&file[..])), (Some(files), ImageSource::Path(Path::new("/data/file")))]
    {
        // The files' owner has to outlive the load, which doesn't keep them.
        let lent = files.as_ref().and_then(|files| files.downgrade().upgrade());
        let (texture, result) = streamed(lent, request(source, D2));
        result.expect("it's valid");
        let texture = texture.expect("it has a base");
        assert_eq!(texture.0.first_level, 2);
        assert_eq!(texture.1.iter().map(Vec::len).collect::<Vec<_>>(), [1024 * 1024, 2048 * 2048]);
        check(texture, &whole);
    }
}

#[test]
fn any_level_can_be_loaded_alone() {
    for (file, target) in [
        (test_file!("etc1s-alpha.ktx2"), D2),
        (test_file!("etc1s-cube-array.ktx2"), D2_ARRAY),
        (test_file!("uastc-array.ktx2"), D2_ARRAY),
        (test_file!("uastc-hdr.ktx2"), D2),
    ] {
        let descriptor = request(ImageSource::Bytes(file), target);
        let opened = run(OpenTexture::open_whole(None, request(ImageSource::Bytes(file), target))).expect("it's valid");
        let parts = (0..opened.levels()).flat_map(|level| {
            let blocks = run(opened.read(level..level + 1)).expect("it's valid").expect("it's in memory");
            run(opened.transcode(level..level + 1, &blocks)).expect("it's valid")
        });
        let parts: Vec<u8> = parts.collect();
        assert!(parts == run(load_compressed(None, descriptor)).expect("it's valid").data[..], "{target:?}");
    }
}

#[test]
fn a_start_that_isnt_in_the_first_read_is_read_again() {
    // One entry, longer than the first read.
    let length = FileStart::FIRST_READ as u32 + 1000;
    let mut key_values = length.to_le_bytes().to_vec();
    key_values.extend(b"KTXwriter\0");
    key_values.resize(4 + length as usize, b'x');
    let file = uastc_with_key_values(1024, &key_values);
    let whole = run(load_compressed(None, request(ImageSource::Bytes(&file), D2))).expect("it's valid");
    let data = Data::new("start", &file);
    let files = data.files();
    let path = request(ImageSource::Path(Path::new("/data/file")), D2);
    let (texture, result) = streamed(files.downgrade().upgrade(), path);
    result.expect("it's valid");
    check(texture.expect("it has a base"), &whole);
}

#[test]
fn a_small_file_is_only_read_once() {
    let file = test_file!("uastc-opaque.ktx2");
    let data = Data::new("once", file);
    let files = data.files();
    let path = request(ImageSource::Path(Path::new("/data/file")), D2);
    let opened = run(OpenTexture::open(Some(files.downgrade()), path)).expect("it's valid").expect("there are files");
    drop(data);
    assert!(run(opened.read(0..opened.levels())).expect("it's in memory").is_some());
}

#[test]
fn a_texture_with_only_a_large_level_is_all_base() {
    // The largest level alone, as if the file had never had any others.
    let file = uastc(1024);
    let start = FileStart::new(&file, file.len() as u64).expect("it's valid");
    let place = start.place(0..1);
    let file = start.file_of(0..1, &file[place.start as usize..place.end as usize]).expect("it's all there");
    let (texture, result) = streamed(None, request(ImageSource::Bytes(&file), D2));
    result.expect("it's valid");
    let (base, later) = texture.expect("it has a base");
    assert_eq!((base.first_level, base.mip_levels, base.data.len(), later.len()), (0, 1, 1024 * 1024, 0));
}

#[test]
fn a_smaller_texture_is_the_end_of_the_whole_one() {
    let large = uastc(2048);
    let whole = run(load_compressed(None, request(ImageSource::Bytes(&large), D2))).expect("it's valid");
    let data = Data::new("smaller", &large);
    let files = data.files();
    for (max_side, side, first_level) in [(4096, 2048_u32, 2), (1024, 1024, 1), (600, 512, 0), (256, 256, 0), (0, 4, 0)]
    {
        let descriptor = |source| request(source, D2).with_max_side(Some(max_side));
        let smaller = run(load_compressed(None, descriptor(ImageSource::Bytes(&large)))).expect("it's valid");
        assert_eq!((smaller.size, smaller.mip_levels), ([side, side, 1], side.ilog2() + 1));
        assert!(whole.data.ends_with(&smaller.data) && smaller.data.len() >= (side * side) as usize);

        let path = ImageSource::Path(Path::new("/data/file"));
        let (texture, result) = streamed(files.downgrade().upgrade(), descriptor(path));
        result.expect("it's valid");
        let texture = texture.expect("it has a base");
        assert_eq!(texture.0.first_level, first_level);
        check(texture, &smaller);
    }

    // ETC1S, whose global data is cut down, as layers.
    let file = test_file!("etc1s-array.ktx2");
    let whole = run(load_compressed(None, request(ImageSource::Bytes(file), D2_ARRAY))).expect("it's valid");
    let descriptor = request(ImageSource::Bytes(file), D2_ARRAY).with_max_side(Some(8));
    let smaller = run(load_compressed(None, descriptor)).expect("it's valid");
    assert_eq!((smaller.size, smaller.mip_levels), ([8, 8, whole.size[2]], whole.mip_levels - 1));
    assert!(whole.data.ends_with(&smaller.data));
}

#[test]
fn a_smaller_texture_fits_where_the_whole_one_doesnt() {
    let file = uastc(2048);
    let limits = Limits { max_texture_dimension_2d: Some(1024), ..LIMITS };
    let descriptor = CompressedLoadDescriptor::new(limits, D2, CompressedFormat::Rgba, ImageSource::Bytes(&file));
    // It's never made smaller without being asked for.
    let error = run(load_compressed(None, CompressedLoadDescriptor { ..descriptor })).err().expect("it's too large");
    assert!(matches!(error, TextureLoadError::Unsupported { reason: UnsupportedReason::TooLarge { .. }, .. }));
    let smaller = run(load_compressed(None, descriptor.with_max_side(Some(1024)))).expect("it fits");
    assert_eq!(smaller.size, [1024, 1024, 1]);
}

#[test]
fn a_damaged_level_leaves_the_base() {
    let mut file = uastc(1024);
    // It's cut short, which the first read doesn't show.
    let data = Data::new("damaged", &file);
    let files = data.files();
    let (sent, bases) = mpsc::channel();
    let path = Path::new("/data/file");
    let result = run(load_parts(
        Some(files.downgrade()),
        request(ImageSource::Path(path), D2),
        || true,
        |base| {
            file.pop();
            std::fs::write(data.0.join("file"), &file).expect("the file is written");
            sent.send(base).expect("this waits for it");
        },
    ));
    assert!(matches!(result, Err(TextureLoadError::Malformed { .. })), "{result:?}");
    let base = bases.try_recv().expect("the base was fine");
    assert_eq!((base.first_level, base.later.into_levels().len()), (1, 0));
}

#[test]
fn a_file_that_grows_while_its_loading_is_another_one() {
    let mut file = uastc(1024);
    let data = Data::new("grown", &file);
    let files = data.files();
    let path = request(ImageSource::Path(Path::new("/data/file")), D2);
    let mut kept = None;
    let result = run(load_parts(
        Some(files.downgrade()),
        path,
        || true,
        |base| {
            kept = Some(base);
            // The level that's left is where it was, and as long.
            file.push(0);
            std::fs::write(data.0.join("file"), &file).expect("the file is written");
        },
    ));
    assert!(matches!(result, Err(TextureLoadError::Malformed { .. })), "{result:?}");
}

#[test]
fn a_file_that_goes_away_after_the_base_isnt_passed_over() {
    let data = Data::new("gone", &uastc(1024));
    let files = data.files();
    let path = Path::new("/data/file");
    let fallback = TextureLoadDescriptor::new(
        LIMITS,
        Target::D2,
        Format::Rgba8Unorm(TexMapRgba::RGBA),
        [ImageSource::Bytes(b"never read")],
    );
    let mut kept = None;
    let result = run(load_parts_or(
        Some(files.downgrade()),
        request(ImageSource::Path(path), D2),
        fallback,
        || true,
        |base| {
            kept = Some(base);
            std::fs::remove_file(data.0.join("file")).expect("the file is there");
        },
    ));
    // A second base would be the fallback's, which `on_base` couldn't even take.
    assert!(matches!(result, Err(TextureLoadError::File(FilesError::NotFound { .. }))), "{result:?}");
    assert_eq!(kept.expect("it has a base").format, wgpu::TextureFormat::Bc7RgbaUnorm);
}

#[test]
fn a_load_stops_once_nobody_wants_the_rest() {
    let data = Data::new("unwanted", &uastc(2048));
    let files = data.files();
    let path = ImageSource::Path(Path::new("/data/file"));
    let weak = || Some(files.downgrade());

    // Before anything is read, and before the base is: a missing file would be an error.
    let missing = ImageSource::Path(Path::new("/data/missing"));
    run(load_parts(weak(), request(missing, D2), || false, |_| panic!("no base"))).expect("it never looks");
    let asked = std::cell::Cell::new(0);
    let is_wanted = || asked.replace(asked.get() + 1) == 0;
    run(load_parts(weak(), request(path, D2), is_wanted, |_| panic!("no base"))).expect("it's valid until then");
    assert_eq!(asked.get(), 2);

    // After the base, with the file gone, which reading another level would find.
    let result = run(load_parts(
        weak(),
        request(path, D2),
        || true,
        |base| {
            std::fs::remove_file(data.0.join("file")).expect("the file is there");
            drop(base);
        },
    ));
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn a_dropped_stream_only_stops_a_load_before_its_texture_arrives() {
    let file = uastc(1024);
    let (stream, load) = load_streamed(None, request(ImageSource::Bytes(&file), D2));
    assert!(!stream.is_finished());
    drop(stream);
    run(load);

    let (sender, stream) = texture_stream();
    assert!(sender.is_wanted());
    drop(stream);
    assert!(!sender.is_wanted());

    // After that, it's the texture that has to be there.
    let (sender, mut stream) = texture_stream();
    let mut kept = None;
    let load = load_parts(
        None,
        request(ImageSource::Bytes(&file), D2),
        || sender.is_wanted(),
        |base| {
            sender.send(base);
            kept = stream.try_next();
            drop(stream);
        },
    );
    run(load).expect("it's valid");
    let base = kept.expect("it arrived").expect("it's valid");
    assert_eq!((base.first_level, base.later.into_levels().len()), (1, 1));
}

#[test]
fn a_load_ends_with_the_carts_files() {
    // It was given the only handle, and has already let it go.
    let data = Data::new("exit", &uastc(1024));
    let (mut stream, load) = load_streamed(Some(data.files()), request(ImageSource::Path(Path::new("/data/file")), D2));
    run(load);
    assert!(stream.try_next().is_none() && stream.is_finished());
}

#[test]
fn files_that_dont_load_whole_dont_stream() {
    let error = |file: &[u8], target| {
        let (texture, result) = streamed(None, request(ImageSource::Bytes(file), target));
        assert!(texture.is_none());
        result.expect_err("it shouldn't load")
    };
    let reason = |file: &[u8], target| match error(file, target) {
        TextureLoadError::Unsupported { reason, .. } => reason,
        error => panic!("{error}"),
    };
    let ktx2 = UnsupportedReason::PixelEncoding(ImageKind::Ktx2);
    assert_eq!(reason(&RGBA8.bytes(), D2), ktx2);
    assert_eq!(reason(test_file!("reject-video.ktx2"), D2_ARRAY), UnsupportedReason::Animated);
    assert!(matches!(reason(test_file!("reject-bottom-up.ktx2"), D2), UnsupportedReason::Contents(_)));
    assert!(matches!(reason(test_file!("uastc-array.ktx2"), D2), UnsupportedReason::WrongShape { .. }));
    assert!(matches!(reason(b"<!DOCTYPE html>", D2), UnsupportedReason::Unrecognized(_)));
    #[cfg(feature = "radiance")]
    assert_eq!(
        reason(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n\0\0\0\0", D2),
        UnsupportedReason::PixelEncoding(ImageKind::Radiance)
    );
    for file in [test_file!("reject-cut-short.ktx2"), &test_file!("uastc-opaque.ktx2")[..100], &ktx2::MAGIC] {
        assert!(matches!(error(file, D2), TextureLoadError::Malformed { .. }));
    }
    let path = request(ImageSource::Path(Path::new("/data/file")), D2);
    let (_, result) = streamed(None, path);
    assert!(matches!(result, Err(TextureLoadError::InvalidRequest(InvalidRequestReason::NoFiles(_)))));
}

#[test]
fn a_load_outlives_what_it_was_given() {
    let file = uastc(1024);
    let data = Data::new("outlives", &file);
    let files = data.files();
    let loads = {
        let path = geeb_core_files::path::PathBuf::from(String::from("/data/file"));
        [ImageSource::Path(&path), ImageSource::Bytes(&file)]
            .map(|source| load_streamed(files.downgrade().upgrade(), request(source, D2)))
    };
    drop(file);
    // On another thread, as a job is natively.
    std::thread::scope(|scope| {
        for (mut stream, load) in loads {
            scope.spawn(move || run(load));
            let texture = run(std::future::poll_fn(|_| match stream.try_next() {
                Some(texture) => std::task::Poll::Ready(texture),
                None => std::task::Poll::Pending,
            }));
            assert_eq!(texture.expect("it's valid").size, [1024, 1024, 1]);
        }
    });
}

#[cfg(feature = "png")]
#[test]
fn a_file_of_another_format_isnt_judged_by_its_start() {
    // Its header goes on past the first read, which would pass for a file that's cut short.
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    let comment = "long ".repeat(FileStart::FIRST_READ as usize);
    encoder.add_text_chunk("Comment".to_owned(), comment).expect("it's Latin-1");
    let mut writer = encoder.write_header().expect("it's written to memory");
    writer.write_image_data(&[255; 4]).expect("it's one pixel");
    writer.finish().expect("it's written to memory");

    let data = Data::new("png", &file);
    let files = data.files();
    let lent = files.downgrade().upgrade();
    let (texture, result) = streamed(lent, request(ImageSource::Path(Path::new("/data/file")), D2));
    assert!(texture.is_none());
    let expected = UnsupportedReason::PixelEncoding(ImageKind::Png);
    assert!(matches!(&result, Err(TextureLoadError::Unsupported { reason, .. }) if *reason == expected), "{result:?}");
}
