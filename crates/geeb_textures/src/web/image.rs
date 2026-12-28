//! An image in the browser, from its file to the texture.
//!
//! Every wait on the browser is the same: a task on the page awaits the promise, writes what came of it into the
//! image's [`Entry`], and wakes the job, which looks there. The calls themselves are made in the job, since they can
//! block, and then count against its time.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::poll_fn,
    task::{Poll, Waker},
};

use geeb_core_jobs::yield_if_due;
use js_sys::{Array, Error, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{DomRectInit, VideoFrame, VideoFrameCopyToOptions, VideoPixelFormat};

use super::{
    bindings::{ImageDecodeResult, ImageDecoder},
    choice::{COPY_BYTES, PIXEL_BYTES, band_rows},
};
use crate::{
    decode::{
        placement::{Line, Placement},
        util::{PixelWriter, RowConverter, Samples},
    },
    load::Format,
    probe::{ChannelOrder, Channels, ImageHeaderInfo},
};

/// How many bands of rows are copied out before waiting for them. A wait can take a frame, however short the copy was,
/// so one for each band would make a large image slow to arrive.
const BANDS_AT_ONCE: usize = 8;

thread_local! {
    /// The images in the browser, by their key.
    static ENTRIES: RefCell<HashMap<u32, Entry>> = RefCell::new(HashMap::new());

    /// The next image's key.
    static NEXT_KEY: Cell<u32> = const { Cell::new(0) };
}

/// Why the browser didn't decode an image.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// It doesn't take the format, or has no `ImageDecoder`.
    Type,

    /// It tried and failed, for this reason.
    Failed(String),
}

/// An image in the browser. Dropping it stops its decode, or frees its pixels.
#[derive(Debug)]
pub(crate) struct BrowserImage {
    key: u32,
}

/// What the browser has of an image.
struct Entry {
    state: State,

    /// Rows being copied out of the frame.
    bands: Vec<Band>,

    /// The job to wake when any of it changes.
    waker: Option<Waker>,
}

/// Rows copied out of a frame, kept to reuse for the next ones.
struct Band {
    pixels: Uint8Array,

    /// Whether the copy worked, once it's done.
    copied: Option<Result<(), String>>,
}

/// How far an image has got.
enum State {
    /// Waiting to hear whether the browser takes its type.
    Asking,

    /// Its file, being copied out of wasm's memory.
    Copying(Uint8Array),
    Decoding(ImageDecoder),
    Decoded(VideoFrame),
    Refused(Refusal),
}

impl Drop for State {
    fn drop(&mut self) {
        // The browser would otherwise hold on to the pixels until it next collects garbage.
        match self {
            Self::Decoding(decoder) => decoder.close(),
            Self::Decoded(frame) => frame.close(),
            Self::Asking | Self::Copying(_) | Self::Refused(_) => {}
        }
    }
}

impl Drop for BrowserImage {
    fn drop(&mut self) {
        // The entry is dropped after the borrow ends. The page may already be gone, along with the thread-local.
        let entry = ENTRIES.try_with(|entries| entries.borrow_mut().remove(&self.key));
        drop(entry);
    }
}

impl BrowserImage {
    /// Decodes a file of the type `mime` in the browser, which leaves its pixels there.
    ///
    /// The frame has to be what the probe found, `header`, or the image is refused.
    pub(crate) async fn decode(mime: &'static str, file: &[u8], header: &ImageHeaderInfo) -> Result<Self, Refusal> {
        let image = Self::new(State::Asking);
        let supported = ImageDecoder::is_type_supported(mime).map_err(|_| Refusal::Type)?;
        let length = file.len() as u32;
        settle(
            image.key,
            supported,
            move |supported| match supported {
                Ok(supported) if supported.is_truthy() => State::Copying(Uint8Array::new_with_length(length)),
                _ => State::Refused(Refusal::Type),
            },
            |entry, state| entry.state = state,
        );
        image.step(|state| matches!(state, State::Copying(_))).await?;

        // Into memory of the browser's own, which can then be handed to the decoder instead of copied again.
        for (index, chunk) in file.chunks(COPY_BYTES).enumerate() {
            let start = (index * COPY_BYTES) as u32;
            image.with(|entry| {
                if let State::Copying(copy) = &entry.state {
                    copy.subarray(start, start + chunk.len() as u32).copy_from(chunk);
                }
            });
            yield_if_due().await;
        }

        image.start_decode(mime, header.width, header.height).map_err(|error| Refusal::Failed(describe(&error)))?;
        image.step(|state| matches!(state, State::Decoded(_))).await?;
        Ok(image)
    }

    /// Reads the pixels out of the browser and writes them to their places in the texture, as its `index`th image.
    ///
    /// # Errors
    ///
    /// Returns the browser's reason if it can't give them.
    pub(crate) async fn read(
        &self,
        texture: &mut [u8],
        format: Format,
        placement: &Placement,
        index: u8,
    ) -> Result<(), String> {
        let (width, order) = self.with(|entry| match &entry.state {
            State::Decoded(frame) => (frame.visible_rect().map_or(0, |rect| rect.width() as usize), order(frame)),
            _ => unreachable!("only a decoded image is read"),
        });
        let mut converter = RowConverter::new(Samples::U8, format);
        let writer = match order {
            // The fourth byte is padding, whose value isn't specified.
            Some(order) => PixelWriter::new(format, index, Channels::Rgb, order).with_padding(),
            None => PixelWriter::new(format, index, Channels::Rgba, ChannelOrder::Rgb),
        };

        let row_bytes = width * PIXEL_BYTES;
        let band_rows = band_rows(width);
        let rows = placement.rows();
        let mut pixels = vec![0; row_bytes * band_rows.min(rows)];
        for first in (0..rows).step_by(band_rows * BANDS_AT_ONCE) {
            let bands = (first..rows).step_by(band_rows).take(BANDS_AT_ONCE);
            for (band, start) in bands.clone().enumerate() {
                self.start_copy(band, start, band_rows.min(rows - start), order.is_none())?;
                yield_if_due().await;
            }
            for (band, start) in bands.enumerate() {
                let pixels = &mut pixels[..row_bytes * band_rows.min(rows - start)];
                self.finish_copy(band, pixels).await?;
                for (row, pixels) in pixels.chunks_exact(row_bytes).enumerate() {
                    let line = Line { row: start + row, first_column: 0, spacing: 1 };
                    writer.write_line(texture, placement, line, converter.convert(pixels));
                    yield_if_due().await;
                }
            }
        }
        Ok(())
    }

    /// Adds an image.
    fn new(state: State) -> Self {
        let key = NEXT_KEY.replace(NEXT_KEY.get().wrapping_add(1));
        ENTRIES.with_borrow_mut(|entries| entries.insert(key, Entry { state, bands: Vec::new(), waker: None }));
        Self { key }
    }

    /// Runs `action` on the image's entry.
    fn with<T>(&self, action: impl FnOnce(&mut Entry) -> T) -> T {
        ENTRIES
            .with_borrow_mut(|entries| action(entries.get_mut(&self.key).expect("it's there until the key is dropped")))
    }

    /// Waits until `ready` gives something, looking again each time the browser is done with a step.
    async fn wait<T>(&self, mut ready: impl FnMut(&mut Entry) -> Option<T>) -> T {
        poll_fn(|context| {
            self.with(|entry| {
                let value = ready(entry);
                if value.is_none() {
                    entry.waker = Some(context.waker().clone());
                }
                value.map_or(Poll::Pending, Poll::Ready)
            })
        })
        .await
    }

    /// Waits until the state `is_done`, or returns why the browser refused the image.
    async fn step(&self, is_done: impl Fn(&State) -> bool) -> Result<(), Refusal> {
        self.wait(|entry| match &mut entry.state {
            State::Refused(refusal) => Some(Err(std::mem::replace(refusal, Refusal::Type))),
            state => is_done(state).then_some(Ok(())),
        })
        .await
    }

    /// Hands the copied file to a decoder.
    fn start_decode(&self, mime: &str, width: u32, height: u32) -> Result<(), JsValue> {
        let decode = self.with(|entry| {
            let State::Copying(file) = &entry.state else { unreachable!("the file has been copied") };
            let buffer = file.buffer();
            let init = Object::new();
            Reflect::set(&init, &"type".into(), &mime.into())?;
            Reflect::set(&init, &"data".into(), &buffer)?;
            // Moved rather than copied, which would block for as long again.
            Reflect::set(&init, &"transfer".into(), &Array::of1(&buffer))?;
            // The pixels as they're stored, whatever the file says about its colour.
            Reflect::set(&init, &"colorSpaceConversion".into(), &"none".into())?;
            let decoder = ImageDecoder::new(&init)?;
            let decode = decoder.decode();
            entry.state = State::Decoding(decoder);
            decode
        })?;
        settle(
            self.key,
            decode,
            move |result| match result {
                Ok(result) => {
                    let frame = State::Decoded(result.unchecked_into::<ImageDecodeResult>().image());
                    let State::Decoded(image) = &frame else { unreachable!("it was just made") };
                    check(image, width, height)
                        .map_or_else(|reason| State::Refused(Refusal::Failed(reason)), |()| frame)
                }
                Err(error) => State::Refused(Refusal::Failed(describe(&error))),
            },
            |entry, state| entry.state = state,
        );
        Ok(())
    }

    /// Starts copying rows out of the frame into the `index`th band, as RGBA if `as_rgba`, and otherwise in the frame's
    /// own format.
    fn start_copy(&self, index: usize, start: usize, count: usize, as_rgba: bool) -> Result<(), String> {
        let copy = self.with(|entry| {
            let State::Decoded(frame) = &entry.state else { unreachable!("only a decoded image is read") };
            // The frame can be larger than the image, which is then somewhere inside it.
            let visible = frame.visible_rect().ok_or("its frame is closed")?;
            let rect = DomRectInit::new();
            rect.set_x(visible.x());
            rect.set_y(visible.y() + start as f64);
            rect.set_width(visible.width());
            rect.set_height(count as f64);
            let options = VideoFrameCopyToOptions::new();
            options.set_rect(&rect);
            // Only where it has to be, since Firefox converts the whole frame each time it's asked.
            if as_rgba {
                options.set_format(VideoPixelFormat::Rgba);
            }

            if index == entry.bands.len() {
                // The first rows are never fewer than the ones after them, so those fit too.
                let bytes = visible.width() as usize * PIXEL_BYTES * count;
                entry.bands.push(Band { pixels: Uint8Array::new_with_length(bytes as u32), copied: None });
            }
            let band = &mut entry.bands[index];
            band.copied = None;
            Ok::<_, String>(frame.copy_to_with_u8_array_and_options(&band.pixels, &options))
        })?;
        settle(
            self.key,
            copy.unchecked_into(),
            |result| result.map(drop).map_err(|error| describe(&error)),
            move |entry, copied| entry.bands[index].copied = Some(copied),
        );
        Ok(())
    }

    /// Waits for the `index`th band's copy, and moves its rows into `pixels`.
    async fn finish_copy(&self, index: usize, pixels: &mut [u8]) -> Result<(), String> {
        self.wait(|entry| entry.bands[index].copied.take()).await?;
        self.with(|entry| entry.bands[index].pixels.subarray(0, pixels.len() as u32).copy_to(pixels));
        Ok(())
    }
}

/// Waits for `promise` on the page, turns what came of it into a value with `convert`, and gives that to the image's
/// entry with `apply`.
///
/// If the image has been dropped by then, so is the value, which closes a frame that nobody else would.
fn settle<T: 'static>(
    key: u32,
    promise: Promise,
    convert: impl FnOnce(Result<JsValue, JsValue>) -> T + 'static,
    apply: impl FnOnce(&mut Entry, T) + 'static,
) {
    spawn_local(async move {
        let value = convert(JsFuture::from(promise).await);
        let waker = ENTRIES.with_borrow_mut(|entries| {
            let entry = entries.get_mut(&key)?;
            apply(entry, value);
            entry.waker.take()
        });
        if let Some(waker) = waker {
            waker.wake();
        }
    });
}

/// Checks that a frame is the image the probe found, the right way up.
fn check(frame: &VideoFrame, width: u32, height: u32) -> Result<(), String> {
    let found = frame.visible_rect().map(|rect| [rect.width(), rect.height()]);
    if found != Some([width.into(), height.into()]) {
        return Err(format!("it decoded to {found:?} pixels rather than {width}×{height}"));
    }
    // Firefox has neither, and turns the pixels itself.
    let is_set = |name: &str| Reflect::get(frame, &name.into()).is_ok_and(|value| value.is_truthy());
    if is_set("rotation") || is_set("flip") {
        return Err("it says the image is turned, and the file's metadata doesn't".to_owned());
    }
    Ok(())
}

/// Returns the order of a frame's channels, or `None` if it isn't stored as pixels of four bytes.
fn order(frame: &VideoFrame) -> Option<ChannelOrder> {
    match frame.format()? {
        VideoPixelFormat::Rgba | VideoPixelFormat::Rgbx => Some(ChannelOrder::Rgb),
        VideoPixelFormat::Bgra | VideoPixelFormat::Bgrx => Some(ChannelOrder::Bgr),
        _ => None,
    }
}

/// Returns a JavaScript error's message, or its debug form if it isn't an `Error`.
fn describe(error: &JsValue) -> String {
    match error.dyn_ref::<Error>() {
        Some(error) => String::from(error.message()),
        None => format!("{error:?}"),
    }
}
