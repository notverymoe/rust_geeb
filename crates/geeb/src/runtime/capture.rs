//! Frame capture: recording a capture after the run that asked for it,
//! polling it back from the GPU, and saving it as a PNG.
//!
//! Natively the PNG goes into `GEEB_CAPTURE_DIR`, or `captures` in the
//! working directory; on web it's offered as a download. Either way the cart
//! is told with [`CartEvent::CaptureFinished`].

use geeb_core_wgpu::{CaptureImage, CaptureReadback, CaptureTarget};

use crate::{Cart, CartEvent, runtime::Runtime};

/// A capture on its way back from the GPU, with the name it was asked for
/// under.
pub(crate) struct PendingCapture {
    /// The name the cart gave.
    name: String,

    /// The readback, which maps once its submit is done.
    readback: CaptureReadback,
}

impl<T: Cart + 'static> Runtime<T> {
    /// Records a capture of `target` under `name`, after the work already
    /// submitted. If it can't be recorded, the cart is told straight away.
    pub(crate) fn start_capture(&mut self, target: CaptureTarget, name: String) {
        let surface = self.window.as_deref().map_or((1, 1), |window| {
            let size = window.surface_size();
            (size.width, size.height)
        });
        let readback = self.wgpu.gpu().and_then(|gpu| self.cart.record_capture(gpu, target, surface));
        match readback {
            Some(readback) => self.captures.push(PendingCapture { name, readback }),
            None => self.finish_capture(name, Err("there's no GPU or framebuffer to capture yet".to_owned())),
        }
    }

    /// Saves every capture that has come back from the GPU, in the order they
    /// were requested, and queues the cart's events for them. Called before
    /// each run, so the events reach that run.
    ///
    /// The device is never polled for this: natively, wgpu completes the
    /// maps during later submits, and polling a lost device panics.
    pub(crate) fn poll_captures(&mut self) {
        if self.captures.is_empty() {
            return;
        }
        for PendingCapture { name, readback } in
            take_leading_done(&mut self.captures, |capture| capture.readback.is_done())
        {
            let result = readback.finish().and_then(|image| save(&name, &image));
            self.finish_capture(name, result);
        }
    }

    /// Logs a finished capture and queues its event for the cart.
    fn finish_capture(&mut self, name: String, result: Result<String, String>) {
        match &result {
            Ok(saved) => log::info!("Captured {name:?} as {saved}"),
            Err(error) => log::error!("Capture {name:?} failed: {error}"),
        }
        self.cart.push_event(CartEvent::CaptureFinished { name, result });
    }
}

/// Removes and returns the leading items of `pending` that are done. One
/// still pending holds back every item behind it, so captures finish in the
/// order they were requested.
fn take_leading_done<T>(pending: &mut Vec<T>, is_done: impl Fn(&T) -> bool) -> Vec<T> {
    let done = pending.iter().take_while(|item| is_done(item)).count();
    pending.drain(..done).collect()
}

/// Encodes `image` as a PNG and saves it under `name`, returning where it
/// went.
fn save(name: &str, image: &CaptureImage) -> Result<String, String> {
    let png = encode_png(image).map_err(|error| format!("couldn't encode the PNG: {error}"))?;
    write(&file_stem(name), &png)
}

/// Encodes `image` as an 8-bit RGBA PNG, tagged as sRGB.
fn encode_png(image: &CaptureImage) -> Result<Vec<u8>, png::EncodingError> {
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.write_header()?.write_image_data(&image.pixels)?;
    Ok(png)
}

/// The file name to save `name` under, without `.png`: its last path
/// component, so a name can't leave the capture directory, or `capture` if
/// that's empty.
fn file_stem(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = last.strip_suffix(".png").unwrap_or(last);
    if stem.is_empty() || stem == "." || stem == ".." { "capture".to_owned() } else { stem.to_owned() }
}

/// Writes `png` into the capture directory as `stem.png`, or as `stem-2.png`
/// and so on if that exists, and returns the path written.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn write(stem: &str, png: &[u8]) -> Result<String, String> {
    use std::path::PathBuf;

    /// The most files one name is numbered up to.
    const MAX_NUMBER: u32 = 10_000;

    let dir = std::env::var_os("GEEB_CAPTURE_DIR").map_or_else(|| PathBuf::from("captures"), PathBuf::from);
    std::fs::create_dir_all(&dir).map_err(|error| format!("couldn't create {}: {error}", dir.display()))?;
    let path = numbered_path(&dir, stem, MAX_NUMBER, std::path::Path::exists)
        .ok_or_else(|| format!("{} already holds {MAX_NUMBER} captures named {stem}", dir.display()))?;
    std::fs::write(&path, png).map_err(|error| format!("couldn't write {}: {error}", path.display()))?;
    Ok(path.display().to_string())
}

/// Returns the first of `stem.png`, `stem-2.png` and so on up to
/// `stem-{max}.png` in `dir` that doesn't `exist`, or `None` if they all do.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn numbered_path(
    dir: &std::path::Path,
    stem: &str,
    max: u32,
    exists: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    (1..=max)
        .map(|n| if n == 1 { dir.join(format!("{stem}.png")) } else { dir.join(format!("{stem}-{n}.png")) })
        .find(|path| !exists(path))
}

/// Offers `png` as a download named `stem.png`, and returns that name. The
/// browser renames it if the user already has one.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn write(stem: &str, png: &[u8]) -> Result<String, String> {
    use wasm_bindgen::{JsCast, closure::Closure};

    /// How long the download's object URL is kept before it's revoked, so
    /// the browser has read it.
    const REVOKE_AFTER_MS: i32 = 60_000;

    let js = |error: wasm_bindgen::JsValue| format!("{error:?}");
    let window = web_sys::window().ok_or("there's no window")?;
    let document = window.document().ok_or("there's no document")?;

    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(png));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("image/png");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).map_err(js)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js)?;

    let file = format!("{stem}.png");
    let anchor: web_sys::HtmlAnchorElement =
        document.create_element("a").map_err(js)?.dyn_into().map_err(|_| "not an anchor element")?;
    anchor.set_href(&url);
    anchor.set_download(&file);
    anchor.click();

    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    window
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), REVOKE_AFTER_MS)
        .map_err(js)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_only_its_last_component_without_png() {
        assert_eq!(file_stem("3-door"), "3-door");
        assert_eq!(file_stem("3-door.png"), "3-door");
        assert_eq!(file_stem("../../etc/passwd"), "passwd");
        assert_eq!(file_stem("shots\\door.png"), "door");
    }

    #[test]
    fn an_empty_name_becomes_capture() {
        for name in ["", ".png", "dir/", "..", "."] {
            assert_eq!(file_stem(name), "capture", "{name:?}");
        }
    }

    #[test]
    fn a_png_round_trips_its_pixels() {
        let image = CaptureImage { width: 2, height: 1, pixels: vec![255, 0, 0, 255, 0, 128, 255, 255] };
        let png = encode_png(&image).expect("encodes");
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().expect("decodes");
        let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
        let info = reader.next_frame(&mut pixels).expect("a frame");
        assert_eq!((info.width, info.height), (2, 1));
        assert_eq!(&pixels[..info.buffer_size()], &image.pixels[..]);
    }

    #[test]
    fn a_capture_behind_a_pending_one_waits() {
        let mut pending = vec![(1, true), (2, false), (3, true)];
        let done = take_leading_done(&mut pending, |&(_, done)| done);
        assert_eq!(done, [(1, true)]);
        assert_eq!(pending, [(2, false), (3, true)], "3 waits behind 2");

        pending[0].1 = true;
        let done = take_leading_done(&mut pending, |&(_, done)| done);
        assert_eq!(done, [(2, true), (3, true)]);
        assert_eq!(pending, []);
    }

    #[test]
    fn nothing_finishes_while_the_first_is_pending() {
        let mut pending = vec![(1, false), (2, true)];
        assert_eq!(take_leading_done(&mut pending, |&(_, done)| done), []);
        assert_eq!(pending, [(1, false), (2, true)]);
    }

    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    mod numbering {
        use std::{
            collections::HashSet,
            path::{Path, PathBuf},
        };

        use super::super::numbered_path;

        /// Returns the path `numbered_path` picks for `door` in `shots`, with
        /// `taken` already there.
        fn pick(taken: &[&str], max: u32) -> Option<PathBuf> {
            let dir = Path::new("shots");
            let taken: HashSet<PathBuf> = taken.iter().map(|file| dir.join(file)).collect();
            numbered_path(dir, "door", max, |path| taken.contains(path))
        }

        #[test]
        fn the_first_capture_takes_the_bare_name() {
            assert_eq!(pick(&[], 10), Some(Path::new("shots").join("door.png")));
        }

        #[test]
        fn later_captures_are_numbered_from_2() {
            assert_eq!(pick(&["door.png"], 10), Some(Path::new("shots").join("door-2.png")));
            assert_eq!(pick(&["door.png", "door-2.png"], 10), Some(Path::new("shots").join("door-3.png")));
        }

        #[test]
        fn past_the_limit_there_is_no_name() {
            assert_eq!(pick(&["door.png", "door-2.png", "door-3.png"], 3), None);
        }
    }
}
