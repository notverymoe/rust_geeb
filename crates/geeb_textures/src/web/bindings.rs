//! The browser's `ImageDecoder`, which web-sys only has behind an unstable flag for the whole build.

use js_sys::{Object, Promise};
use wasm_bindgen::{JsValue, prelude::wasm_bindgen};
use web_sys::VideoFrame;

#[wasm_bindgen]
extern "C" {
    /// Decodes one file.
    pub(crate) type ImageDecoder;

    /// Takes the file and its type, and fails if there's no such class.
    #[wasm_bindgen(constructor, catch)]
    pub(crate) fn new(init: &Object) -> Result<ImageDecoder, JsValue>;

    /// Gives whether the browser decodes a MIME type, and fails if there's no such class.
    #[wasm_bindgen(static_method_of = ImageDecoder, js_name = isTypeSupported, catch)]
    pub(crate) fn is_type_supported(mime: &str) -> Result<Promise, JsValue>;

    /// Decodes the first frame.
    #[wasm_bindgen(method, catch)]
    pub(crate) fn decode(this: &ImageDecoder) -> Result<Promise, JsValue>;

    /// Lets go of the file, and stops a decode that isn't done.
    #[wasm_bindgen(method)]
    pub(crate) fn close(this: &ImageDecoder);

    /// What a decode gives.
    pub(crate) type ImageDecodeResult;

    /// The decoded frame.
    #[wasm_bindgen(method, getter)]
    pub(crate) fn image(this: &ImageDecodeResult) -> VideoFrame;
}
