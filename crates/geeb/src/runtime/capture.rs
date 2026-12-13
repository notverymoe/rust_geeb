//! Frame capture: recording a capture after the run that asked for it,
//! polling it back from the GPU, and saving it as a PNG through the cart's
//! files.
//!
//! Natively the PNG goes into the capture directory, which is `captures` in
//! the working directory unless the files settings or `GEEB_CAPTURE_DIR` say
//! otherwise; on web it's offered as a download. Either way the cart is told
//! with [`CartEvent::CaptureFinished`].

use std::{error::Error, future::Future, pin::Pin};

use geeb_core_files::{Files, FilesError, poll_once};
use geeb_core_wgpu::{CaptureImage, CaptureReadback, CaptureTarget};

use crate::{Cart, CartEvent, runtime::Runtime};

/// A capture between its request and the cart's event, with the name it was
/// asked for under.
pub(crate) struct PendingCapture {
    /// The name the cart gave.
    name: String,

    /// How far it has got.
    stage: Stage,
}

/// How far a capture has got.
enum Stage {
    /// Coming back from the GPU: the readback maps once its submit is done.
    Reading(CaptureReadback),

    /// Being written by the cart's files.
    Writing(Pin<Box<dyn Future<Output = Result<String, FilesError>>>>),

    /// Saved, with where it went, or failed, with why.
    Finished(Result<String, String>),
}

impl PendingCapture {
    /// Moves the capture on as far as it can go now, and returns whether the
    /// captures behind it may move on too: not while it's still coming back
    /// from the GPU, so they start writing in the order they were asked for.
    fn advance(&mut self, files: &Files) -> bool {
        if let Stage::Reading(readback) = &self.stage {
            if !readback.is_done() {
                return false;
            }
            let Stage::Reading(readback) = std::mem::replace(&mut self.stage, Stage::Finished(Ok(String::new())))
            else {
                unreachable!("the stage was just matched as reading");
            };
            self.stage = match readback.finish().and_then(|image| encode(&image)) {
                Ok(png) => Stage::Writing(Box::pin(files.write_capture(&self.name, "png", png))),
                Err(error) => Stage::Finished(Err(error)),
            };
        }
        if let Stage::Writing(write) = &mut self.stage
            && let Some(result) = poll_once(write.as_mut())
        {
            self.stage = Stage::Finished(result.map_err(|error| describe(&error)));
        }
        true
    }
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
            Some(readback) => self.captures.push(PendingCapture { name, stage: Stage::Reading(readback) }),
            None => self.finish_capture(name, Err("there's no GPU or framebuffer to capture yet".to_owned())),
        }
    }

    /// Moves every capture on: those back from the GPU are encoded and
    /// handed to the cart's files to write, and those written are finished,
    /// in the order they were requested, queueing the cart's events for them.
    /// Called before each run, so the events reach that run; a write that's
    /// still going finishes in a later one.
    ///
    /// The device is never polled for this: natively, wgpu completes the
    /// maps during later submits, and polling a lost device panics.
    pub(crate) fn poll_captures(&mut self) {
        if self.captures.is_empty() {
            return;
        }
        for capture in &mut self.captures {
            if !capture.advance(&self.files) {
                break;
            }
        }
        for PendingCapture { name, stage } in
            take_leading_done(&mut self.captures, |capture| matches!(capture.stage, Stage::Finished(_)))
        {
            let Stage::Finished(result) = stage else {
                unreachable!("only finished captures are taken");
            };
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

/// Encodes `image` as a PNG, or says why it couldn't be.
fn encode(image: &CaptureImage) -> Result<Vec<u8>, String> {
    encode_png(image).map_err(|error| format!("couldn't encode the PNG: {error}"))
}

/// Describes a failed write with its cause, which the error's own message
/// leaves to its source.
fn describe(error: &FilesError) -> String {
    match error.source() {
        Some(source) => format!("{error}: {source}"),
        None => error.to_string(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
