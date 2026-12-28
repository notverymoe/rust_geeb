//! Web: the browser's own frame times, and the samples downloaded as a file.
//!
//! GEEB takes a redraw's time from the document timeline, chosen from
//! these times, so the cart records it to check `dt` against. Browsers
//! pass `requestAnimationFrame` callbacks the frame's vsync-aligned time
//! rather than when the callback runs, and winit doesn't pass it on, but
//! `document.timeline.currentTime` should read the same value during the
//! callback, which `RedrawRequested` runs in. The cart records both, so the
//! summary can check that they match.

use std::{cell::Cell, rc::Rc};

use wasm_bindgen::{JsCast, JsValue, closure::Closure};

use super::FrameTimes;

/// The platform's name, for the file name.
pub(crate) const NAME: &str = "web";

/// Reads the browser's frame times once a run: the document timeline's
/// current time, and the timestamp `requestAnimationFrame` passed the cart's
/// own callback.
///
/// Each read registers the callback for the next frame. That happens during
/// the cart's run, before GEEB presents and winit registers its own callback
/// for the next redraw, so the cart's runs first in the next frame, and its
/// timestamp is waiting when that redraw reaches the cart.
pub(crate) struct FrameClock {
    /// The timestamp the callback last received, taken by the next read.
    latest: Rc<Cell<Option<f64>>>,

    /// The callback, kept alive for as long as the cart runs.
    callback: Closure<dyn FnMut(f64)>,

    /// The id of the callback's registration while it waits for a frame,
    /// cancelled on drop, so the browser never calls the callback after it's
    /// freed.
    pending: Rc<Cell<Option<i32>>>,
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        if let (Some(id), Some(window)) = (self.pending.take(), web_sys::window()) {
            // A failed cancel can only mean the registration is already gone.
            let _ = window.cancel_animation_frame(id);
        }
    }
}

impl FrameClock {
    /// Creates the clock. The callback isn't registered until the first read.
    pub(crate) fn new() -> Self {
        let latest = Rc::new(Cell::new(None));
        let pending = Rc::new(Cell::new(None));
        let callback: Closure<dyn FnMut(f64)> = Closure::new({
            let (latest, pending) = (Rc::clone(&latest), Rc::clone(&pending));
            move |timestamp: f64| {
                pending.set(None);
                latest.set(Some(timestamp));
            }
        });
        Self { latest, callback, pending }
    }

    /// Returns this frame's times, and registers the callback for the next
    /// frame.
    ///
    /// The callback's timestamp is taken, so a frame whose callback didn't
    /// run reads `None` rather than the frame before's.
    pub(crate) fn read(&self) -> FrameTimes {
        let window = web_sys::window();
        let timeline =
            window.as_ref().and_then(web_sys::Window::document).and_then(|document| document.timeline().current_time());
        // In a hidden tab, fallback ticks read while no frame comes, and only
        // one registration may wait: drop only knows of one to cancel.
        if let Some(window) = &window
            && self.pending.get().is_none()
        {
            // A failed registration only leaves the next frame's timestamp
            // missing, which the summary counts.
            self.pending.set(window.request_animation_frame(self.callback.as_ref().unchecked_ref()).ok());
        }
        FrameTimes { timeline, raf: self.latest.take() }
    }
}

/// Returns the wall-clock time in whole seconds since the Unix epoch.
pub(crate) fn stamp() -> u64 {
    (js_sys::Date::now() / 1000.0) as u64
}

/// Downloads the samples as a file called `name`, and returns how they went.
///
/// The download is started by clicking a link to a blob of the samples. Its
/// object URL isn't revoked: revoking it straight away can cancel the
/// download in some browsers, and the page has nothing else to do once the
/// run ends.
pub(crate) fn save(name: &str, contents: &str) -> Result<String, String> {
    let window = web_sys::window().ok_or_else(|| "no window".to_owned())?;
    let document = window.document().ok_or_else(|| "no document".to_owned())?;
    let body = document.body().ok_or_else(|| "no body".to_owned())?;

    let parts = js_sys::Array::of1(&JsValue::from_str(contents));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/csv");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).map_err(describe)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(describe)?;

    let anchor: web_sys::HtmlAnchorElement =
        document.create_element("a").map_err(describe)?.dyn_into().map_err(|_| "couldn't create a link".to_owned())?;
    anchor.set_href(&url);
    anchor.set_download(name);
    body.append_child(&anchor).map_err(describe)?;
    anchor.click();
    anchor.remove();
    Ok(format!("downloaded as {name}"))
}

/// Describes a JavaScript error for the log.
fn describe(error: JsValue) -> String {
    format!("{error:?}")
}
