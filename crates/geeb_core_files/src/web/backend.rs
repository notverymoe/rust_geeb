//! The web backend: `/data/` over `fetch`, `/save/` in the origin's private
//! file system, NVRAM in `localStorage`, and captures as downloads.

use std::{
    ops::Range,
    sync::{Mutex, PoisonError},
};

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomException, File, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions,
    FileSystemGetFileOptions, FileSystemWritableFileStream, Headers, RequestInit, Response, Storage, Window,
};

use crate::{
    FilesError, FilesResult, InvalidPathReason, NvramError, PartialRead, PlatformError, oneshot,
    path::{CheckedPath, Component, Mount, Path, PathBuf},
    web::{
        encode,
        range::{ContentRange, range_header},
        resolve::ResolvedWeb,
    },
};

/// The web backend: `/data/` is fetched from the data URL, `/save/` is kept
/// in the origin's private file system (OPFS), in a directory of the cart's
/// own, and the NVRAM is one `localStorage` value, as base64.
///
/// Every file operation runs as a browser task, since the browser's futures
/// aren't `Send`. The browser drives those tasks between GEEB's callbacks,
/// with no executor needed, and each answers on a one-shot channel that the
/// operation's own future waits on.
///
/// Tasks interleave at every `await`, so `/save/` operations wait their turn
/// in the order they were asked, as the native I/O thread does them.
/// Otherwise a read could take its copy of a file before an earlier write's
/// `close` commits it, and two writes' `close`s could land in either order,
/// since OPFS lets several writable streams hold one file. `/data/` reads
/// don't wait, since nothing writes there.
#[derive(Debug)]
pub(crate) struct FilesWebBackend {
    /// The data URL and the cart's storage names.
    resolved: ResolvedWeb,

    /// Resolves when the last `/save/` operation asked for has finished, if
    /// one has been asked for. Each operation takes it, and leaves its own.
    last_save: Mutex<Option<oneshot::Receiver<()>>>,
}

/// A `/save/` operation's place in line.
#[derive(Debug)]
struct SaveTurn {
    /// Resolves when the operation before this one finishes.
    previous: Option<oneshot::Receiver<()>>,

    /// Dropped when this operation finishes, which lets the next one start.
    finished: oneshot::Sender<()>,
}

impl SaveTurn {
    /// Waits for the operation before this one, and returns what this one
    /// holds until it finishes.
    async fn wait(self) -> oneshot::Sender<()> {
        if let Some(previous) = self.previous {
            // `None` only means the earlier task ended without sending,
            // which is how every task ends.
            let _ = previous.await;
        }
        self.finished
    }
}

/// Why a fetch failed, before it's tied to its path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FetchFailure {
    /// The server answered 404.
    NotFound,

    /// The server answered with another status that isn't success.
    Status(u16),

    /// No response arrived, with the browser's description.
    Network(String),
}

impl FilesWebBackend {
    /// Creates the backend over `resolved`.
    pub(crate) const fn new(resolved: ResolvedWeb) -> Self {
        Self { resolved, last_save: Mutex::new(None) }
    }

    /// Takes the next place in line for a `/save/` operation.
    fn take_save_turn(&self) -> SaveTurn {
        let (finished, next) = oneshot::channel();
        let previous = self.last_save.lock().unwrap_or_else(PoisonError::into_inner).replace(next);
        SaveTurn { previous, finished }
    }

    /// Starts reading `checked` as a browser task, from the data URL or
    /// OPFS by its mount, and returns the receiver its result will arrive on.
    /// It reads the bytes in `range`, or all of them.
    fn start_read(
        &self,
        checked: CheckedPath,
        range: Option<Range<u64>>,
    ) -> oneshot::Receiver<FilesResult<PartialRead>> {
        let (reply, response) = oneshot::channel();
        let data_url = encode::data_url(&self.resolved.data_url, &checked.within);
        let prefix = self.resolved.save_prefix.clone();
        let turn = (checked.mount == Mount::Save).then(|| self.take_save_turn());
        wasm_bindgen_futures::spawn_local(async move {
            // Held until the task ends, however it ends.
            let _finished = match turn {
                Some(turn) => Some(turn.wait().await),
                None => None,
            };
            // A read whose future was dropped is cancelled before it starts.
            if reply.is_closed() {
                return;
            }
            let result = match checked.mount {
                Mount::Data => fetch(&data_url, range).await.map_err(|failure| match failure {
                    FetchFailure::NotFound => FilesError::NotFound { path: checked.full, hint: None },
                    FetchFailure::Status(status) => FilesError::failed(checked.full, PlatformError::Http(status)),
                    FetchFailure::Network(message) => FilesError::failed(checked.full, PlatformError::Network(message)),
                }),
                Mount::Save => opfs_read(&prefix, &checked.within, range).await.map_err(|error| {
                    if is_not_found(&error) {
                        FilesError::NotFound { path: checked.full, hint: None }
                    } else {
                        FilesError::failed(checked.full, PlatformError::Storage(describe(&error)))
                    }
                }),
            };
            reply.send(result);
        });
        response
    }

    /// Starts writing `data` as `checked`, a path in `/save/`, as a browser
    /// task, and returns the receiver its result will arrive on. The write
    /// goes ahead even if nobody waits for it.
    fn start_write(&self, checked: CheckedPath, data: Vec<u8>) -> oneshot::Receiver<FilesResult<()>> {
        let (reply, response) = oneshot::channel();
        let prefix = self.resolved.save_prefix.clone();
        let turn = self.take_save_turn();
        wasm_bindgen_futures::spawn_local(async move {
            let _finished = turn.wait().await;
            let result = opfs_write(&prefix, &checked.within, &data)
                .await
                .map_err(|error| FilesError::failed(checked.full, PlatformError::Storage(describe(&error))));
            reply.send(result);
        });
        response
    }
}

impl FilesWebBackend {
    /// [`Files::read_bytes`](crate::Files::read_bytes): fetches `/data/`,
    /// or reads `/save/` from OPFS in its turn, as a browser task.
    pub(crate) fn read_bytes(
        &self,
        path: impl AsRef<Path>,
    ) -> impl Future<Output = FilesResult<Vec<u8>>> + Send + 'static {
        let read = self.read(path.as_ref(), None);
        async move { Ok(read.await?.bytes) }
    }

    /// [`Files::read_range`](crate::Files::read_range): asks the server for
    /// the range, or reads it from OPFS in its turn, as a browser task.
    pub(crate) fn read_range(
        &self,
        path: impl AsRef<Path>,
        range: Range<u64>,
    ) -> impl Future<Output = FilesResult<PartialRead>> + Send + 'static {
        self.read(path.as_ref(), Some(range))
    }

    /// Starts a read of the bytes in `range` of the file at `path`, or of all
    /// of them.
    fn read(
        &self,
        path: &Path,
        range: Option<Range<u64>>,
    ) -> impl Future<Output = FilesResult<PartialRead>> + Send + use<> {
        // Check the path and start the read now, so the future owns only the
        // receiver. A bad path comes out of the first poll.
        let started = CheckedPath::try_new(path).map(|checked| (checked.full.clone(), self.start_read(checked, range)));
        async move {
            let (full, response) = started?;
            response.await.unwrap_or_else(|| Err(task_stopped(full)))
        }
    }

    /// [`Files::write_bytes`](crate::Files::write_bytes): writes to OPFS
    /// through a writable stream in its turn, as a browser task.
    pub(crate) fn write_bytes(
        &self,
        path: impl AsRef<Path>,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<()>> + Send + 'static {
        let data = data.into();
        let started = CheckedPath::try_new(path.as_ref()).and_then(|checked| {
            if checked.mount != Mount::Save {
                return Err(FilesError::invalid(checked.full, InvalidPathReason::ReadOnly));
            }
            Ok((checked.full.clone(), self.start_write(checked, data)))
        });
        async move {
            let (full, response) = started?;
            response.await.unwrap_or_else(|| Err(task_stopped(full)))
        }
    }

    /// [`Files::write_capture`](crate::Files::write_capture): offers the
    /// capture as a download straight away, so the future is ready at once.
    #[allow(clippy::unused_self, reason = "it matches the native backend's signature, which `Files` forwards to")]
    pub(crate) fn write_capture(
        &self,
        name: &str,
        extension: &str,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<String>> + Send + 'static {
        // A download is offered at once; the browser numbers it if the user
        // already has a file by that name.
        let file = crate::capture::numbered_name(&crate::capture::capture_stem(name, extension), extension, 1);
        let result = match offer_download(&file, &data.into()) {
            Ok(()) => Ok(file),
            Err(reason) => Err(FilesError::failed(PathBuf::from(file), PlatformError::Download(reason))),
        };
        async move { result }
    }

    /// [`Files::read_nvram`](crate::Files::read_nvram): reads and decodes
    /// the cart's `localStorage` value, a missing one being `None`.
    pub(crate) fn read_nvram(&self) -> Result<Option<Vec<u8>>, NvramError> {
        let failed = |reason: String| NvramError::Failed(PlatformError::Storage(reason));
        let (window, storage) = local_storage().map_err(failed)?;
        let Some(text) = storage
            .get_item(&encode::nvram_key(&self.resolved.save_prefix))
            .map_err(|error| failed(format!("couldn't read it: {}", describe(&error))))?
        else {
            return Ok(None);
        };
        window
            .atob(&text)
            .ok()
            .and_then(|binary| encode::binary_to_bytes(&binary))
            .map(Some)
            .ok_or_else(|| failed("the stored value isn't base64".to_owned()))
    }

    /// [`Files::write_nvram`](crate::Files::write_nvram): encodes `data` as
    /// base64 into the cart's `localStorage` value, which `setItem` replaces
    /// whole or not at all.
    pub(crate) fn write_nvram(&self, data: impl AsRef<[u8]>) -> Result<(), NvramError> {
        let data = data.as_ref();
        NvramError::check_size(data)?;
        let failed = |reason: String| NvramError::Failed(PlatformError::Storage(reason));
        let (window, storage) = local_storage().map_err(failed)?;
        let text = window
            .btoa(&encode::bytes_to_binary(data))
            .map_err(|error| failed(format!("couldn't encode it: {}", describe(&error))))?;
        storage.set_item(&encode::nvram_key(&self.resolved.save_prefix), &text).map_err(|error| {
            // Browsers name the quota error rather than giving it a class of
            // its own, so the name is what tells it apart.
            if dom_error_name(&error).as_deref() == Some("QuotaExceededError") {
                failed("the browser's storage quota is full".to_owned())
            } else {
                failed(format!("couldn't write it: {}", describe(&error)))
            }
        })
    }
}

/// Fetches the bytes in `range` of the file at `url`, or all of them.
async fn fetch(url: &str, range: Option<Range<u64>>) -> Result<PartialRead, FetchFailure> {
    if let Some(range) = &range {
        // An empty range can't be asked for, so its length comes with a byte.
        let asked = if range.is_empty() { 0..1 } else { range.clone() };
        let response = respond(url, Some(&asked)).await?;
        // It's missing if another origin's server doesn't expose it.
        let content = response.headers().get("Content-Range").ok().flatten();
        let content = content.as_deref().and_then(ContentRange::parse);
        match (response.status(), content) {
            (206, Some(content)) if content.covers(&asked) => {
                let bytes = body(&response, 0..range.end.saturating_sub(range.start)).await?.bytes;
                return Ok(PartialRead { bytes, file_length: content.file_length });
            }
            // The range is past the end.
            (416, Some(ContentRange { sent: None, file_length })) => {
                return Ok(PartialRead { bytes: Vec::new(), file_length });
            }
            // It isn't what was asked for, so the whole file is.
            (206 | 416, _) => {}
            // The server doesn't take ranges, and sent the whole file.
            _ => return body(&response, range.clone()).await,
        }
    }
    let response = respond(url, None).await?;
    if response.status() == 416 {
        return Err(FetchFailure::Status(416));
    }
    body(&response, range.unwrap_or(0..u64::MAX)).await
}

/// Requests `url`, or the bytes in `range` of it, and returns the response if
/// the server answered with success, or that the range is past the end.
async fn respond(url: &str, range: Option<&Range<u64>>) -> Result<Response, FetchFailure> {
    let network = |error: JsValue| FetchFailure::Network(describe(&error));
    let window = web_sys::window().ok_or_else(|| FetchFailure::Network("there's no window".to_owned()))?;
    let init = RequestInit::new();
    if let Some(range) = range {
        // The browser then asks for no compression either, which the range
        // would be of.
        let headers = Headers::new().map_err(network)?;
        headers.set("Range", &range_header(range)).map_err(network)?;
        init.set_headers(&headers);
    }
    let response = JsFuture::from(window.fetch_with_str_and_init(url, &init)).await.map_err(network)?;
    let response: Response = response.dyn_into().map_err(network)?;
    match response.status() {
        404 => Err(FetchFailure::NotFound),
        status if !response.ok() && status != 416 => Err(FetchFailure::Status(status)),
        _ => Ok(response),
    }
}

/// Returns the bytes in `range` of a response's body, or as many as it has of
/// them, with the whole body's length.
async fn body(response: &Response, range: Range<u64>) -> Result<PartialRead, FetchFailure> {
    let network = |error: JsValue| FetchFailure::Network(describe(&error));
    let buffer = JsFuture::from(response.array_buffer().map_err(network)?).await.map_err(network)?;
    let bytes = Uint8Array::new(&buffer);
    // Cut before it's copied into the cart's memory, which never shrinks.
    let [start, end] = [range.start, range.end].map(|at| u32::try_from(at).unwrap_or(u32::MAX).min(bytes.length()));
    Ok(PartialRead { bytes: bytes.subarray(start, end.max(start)).to_vec(), file_length: u64::from(bytes.length()) })
}

/// Returns the OPFS file at `within`, under the cart's directory `prefix`,
/// creating it and its directories if `create` is set.
async fn opfs_file(prefix: &str, within: &Path, create: bool) -> Result<FileSystemFileHandle, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("there's no window"))?;
    let root: FileSystemDirectoryHandle =
        JsFuture::from(window.navigator().storage().get_directory()).await?.dyn_into()?;

    let dir_options = FileSystemGetDirectoryOptions::new();
    dir_options.set_create(create);
    let mut dir: FileSystemDirectoryHandle =
        JsFuture::from(root.get_directory_handle_with_options(prefix, &dir_options)).await?.dyn_into()?;

    // A normalised path within a mount has only normal components, and at
    // least one.
    let names: Vec<&str> = within
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name),
            Component::CurDir | Component::ParentDir => None,
        })
        .collect();
    let Some((file, dirs)) = names.split_last() else {
        return Err(JsValue::from_str("the path names no file"));
    };
    for name in dirs {
        dir = JsFuture::from(dir.get_directory_handle_with_options(name, &dir_options)).await?.dyn_into()?;
    }

    let file_options = FileSystemGetFileOptions::new();
    file_options.set_create(create);
    JsFuture::from(dir.get_file_handle_with_options(file, &file_options)).await?.dyn_into()
}

/// Reads the OPFS file at `within`, under the cart's directory `prefix`: the
/// bytes in `range`, or all of them.
async fn opfs_read(prefix: &str, within: &Path, range: Option<Range<u64>>) -> Result<PartialRead, JsValue> {
    let handle = opfs_file(prefix, within, false).await?;
    let file: File = JsFuture::from(handle.get_file()).await?.dyn_into()?;
    // JavaScript's numbers hold any real file's length exactly.
    let file_length = file.size() as u64;
    let body = match range {
        // It takes a range past the end for as much as there is.
        Some(range) => file.slice_with_f64_and_f64(range.start as f64, range.end as f64)?.array_buffer(),
        None => file.array_buffer(),
    };
    Ok(PartialRead { bytes: Uint8Array::new(&JsFuture::from(body).await?).to_vec(), file_length })
}

/// Writes `data` as the OPFS file at `within`, under the cart's directory
/// `prefix`. A writable stream writes into a copy that replaces the file
/// only when it's closed, so an interrupted write leaves the earlier file.
async fn opfs_write(prefix: &str, within: &Path, data: &[u8]) -> Result<(), JsValue> {
    let handle = opfs_file(prefix, within, true).await?;
    let writable: FileSystemWritableFileStream = JsFuture::from(handle.create_writable()).await?.dyn_into()?;
    JsFuture::from(writable.write_with_u8_array(data)?).await?;
    JsFuture::from(writable.close()).await?;
    Ok(())
}

/// Returns whether `error` means the OPFS entry doesn't exist: it's missing,
/// or a directory on the way is a file.
fn is_not_found(error: &JsValue) -> bool {
    matches!(dom_error_name(error).as_deref(), Some("NotFoundError" | "TypeMismatchError"))
}

/// Returns the name of `error` if it's a `DOMException`, such as
/// `NotFoundError`.
fn dom_error_name(error: &JsValue) -> Option<String> {
    error.dyn_ref::<DomException>().map(DomException::name)
}

/// Returns the window and its `localStorage`, or why there's none, as in
/// some private windows, or when it's blocked.
fn local_storage() -> Result<(Window, Storage), String> {
    let window = web_sys::window().ok_or_else(|| "there's no window".to_owned())?;
    match window.local_storage() {
        Ok(Some(storage)) => Ok((window, storage)),
        Ok(None) => Err("localStorage is unavailable".to_owned()),
        Err(error) => Err(format!("localStorage is blocked: {}", describe(&error))),
    }
}

/// Offers `data` to the user as a download named `file`, through a link to
/// it that's clicked without being added to the page.
fn offer_download(file: &str, data: &[u8]) -> Result<(), String> {
    /// How long the download's object URL is kept before it's revoked, so
    /// the browser has read it.
    const REVOKE_AFTER_MS: i32 = 60_000;

    let js = |error: JsValue| describe(&error);
    let window = web_sys::window().ok_or("there's no window")?;
    let document = window.document().ok_or("there's no document")?;

    let parts = js_sys::Array::of1(&Uint8Array::from(data));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(js)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(js)?;

    let anchor: web_sys::HtmlAnchorElement =
        document.create_element("a").map_err(js)?.dyn_into().map_err(|_| "not an anchor element")?;
    anchor.set_href(&url);
    anchor.set_download(file);
    anchor.click();

    let revoke = wasm_bindgen::closure::Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    window
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), REVOKE_AFTER_MS)
        .map_err(js)?;
    Ok(())
}

/// The error for an operation whose browser task ended without answering,
/// which only a panic does.
fn task_stopped(path: PathBuf) -> FilesError {
    FilesError::failed(path, PlatformError::Storage("the browser task stopped unanswered".to_owned()))
}

/// Describes a JavaScript error: its message if it's an `Error`, otherwise
/// its debug form.
fn describe(error: &JsValue) -> String {
    match error.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => format!("{error:?}"),
    }
}
