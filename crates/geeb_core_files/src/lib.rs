//! The cart's files: `/data/` and `/save/` as mounts in one virtual file
//! system, read and written as futures, and the cart's NVRAM, one small blob
//! written synchronously for checkpoints.
//!
//! It owns where the files live on each platform (directories natively,
//! `fetch`, the origin's private file system and `localStorage` on web), the
//! path rules, exact case natively, ordering and atomic writes. It also writes
//! captures for `geeb`, outside the VFS. It runs no executor: its futures
//! need no particular one, so carts await them in GEEB's jobs, and `geeb`
//! polls its own captures with [`poll_once`]. It depends on no other GEEB
//! crate; `geeb` fills in its
//! [`FilesIdentity`] from `geeb_main!`.

#![forbid(unsafe_code)]

use std::{
    ops::Range,
    sync::{Arc, Weak},
};

/// VFS paths, such as `/data/textures/door.png`: `relative-path`'s types,
/// re-exported so carts don't depend on it themselves.
///
/// They're in their own module, as `std::path`'s are, since native code uses
/// both kinds of path side by side.
pub mod path;
use path::Path;

mod error;
pub use error::{FilesError, FilesResult, FilesStartError, InvalidPathReason, NvramError, PlatformError};

/// The most bytes a cart's NVRAM can hold. Small enough to write well within
/// a checkpoint, Android's included, and to leave room in web's storage,
/// which every cart on an origin shares.
pub const NVRAM_CAP: usize = 64 * 1024;

mod capture;

mod oneshot;

mod poll;
pub use poll::poll_once;

/// Who the cart is, as far as its files care: it names the per-user data
/// directory natively, and keeps carts sharing a web origin apart.
///
/// [`Files::new`] checks it, since `directories` puts the parts into paths
/// unchanged: an empty application would put the save directory straight
/// into the shared per-user data directory on Linux, and a part holding `..`
/// or a separator would put it outside the cart's own directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilesIdentity {
    /// A reverse domain's top level, such as `moe`. Only web's storage names
    /// use it.
    pub qualifier: String,

    /// The organization making the cart, such as `notvery`. Windows uses it
    /// as the data directory's parent folder; Linux ignores it.
    pub organization: String,

    /// The cart's name, such as `blackout`. Linux uses it alone, lowercased
    /// and with whitespace removed.
    pub application: String,
}

impl FilesIdentity {
    /// Returns an error if a part can't name a folder: the application must
    /// not be empty or only whitespace, and no part may be `.` or `..` or
    /// hold `/`, `\` or `:`. The qualifier and organization may be empty,
    /// since they're left out of the paths then.
    fn check(&self) -> Result<(), FilesStartError> {
        let invalid =
            |part, value: &str, reason| FilesStartError::InvalidIdentity { part, value: value.to_owned(), reason };
        if self.application.trim().is_empty() {
            return Err(invalid("application", &self.application, "it's empty"));
        }
        let parts =
            [("qualifier", &self.qualifier), ("organization", &self.organization), ("application", &self.application)];
        for (part, value) in parts {
            if value == "." || value == ".." {
                return Err(invalid(part, value, "it's `.` or `..`"));
            }
            if value.contains(['/', '\\', ':']) {
                return Err(invalid(part, value, "it holds `/`, `\\` or `:`"));
            }
        }
        Ok(())
    }
}

/// Where a cart's files live, on each platform.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FilesSettings {
    /// Where the mounts are natively.
    pub on_native: FilesNativeSettings,

    /// Where the mounts are on web.
    pub on_web: FilesWebSettings,
}

/// The cart's files: `/data/` and `/save/` in one namespace, and the cart's
/// NVRAM.
///
/// Files are asynchronous, reads and writes alike, since on web they can only
/// be. The returned futures own everything they need, so they're `Send` and
/// `'static` and can move into a job, or be polled each tick with
/// [`poll_once`]. Path errors are found before a future is built, and
/// come out of its first poll without any I/O.
///
/// NVRAM is synchronous, so a cart can save it in a checkpoint and know
/// it's written before the process can be killed. It's one small blob,
/// at most [`NVRAM_CAP`] bytes, for the state a checkpoint needs; everything
/// else goes in `/save/`.
///
/// Each method forwards to the backend the target compiles. Both backends
/// must offer every method with a matching signature, or this stops
/// compiling on the target whose backend drifted.
///
/// The backend is shared, so [`downgrade`](Self::downgrade) can lend it to
/// jobs without letting them keep it alive: natively, the I/O thread stops,
/// after the writes already queued, once the owner drops its `Files`.
#[derive(Debug)]
pub struct Files {
    /// The backend for the target being compiled.
    backend: Arc<Backend>,
}

/// Part of a file, from [`Files::read_range`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialRead {
    /// The bytes that were asked for, or as many as the file has of them.
    pub bytes: Vec<u8>,

    /// The whole file's length.
    pub file_length: u64,
}

/// A handle to [`Files`] that doesn't keep them alive, for lending them to
/// jobs. [`upgrade`](Self::upgrade) gives the files while their owner still
/// has them.
#[derive(Debug, Clone)]
pub struct WeakFiles {
    /// The shared backend, held weakly.
    backend: Weak<Backend>,
}

impl WeakFiles {
    /// Returns the files, or `None` once their owner has dropped them, such
    /// as at exit.
    ///
    /// Use the files to start reads and writes, then let them go: holding
    /// them keeps the files open past their owner, and natively that delays
    /// the I/O thread's stop.
    #[must_use]
    pub fn upgrade(&self) -> Option<Files> {
        self.backend.upgrade().map(|backend| Files { backend })
    }
}

impl Files {
    /// Sets up the files for the cart `identity` names, with its mounts
    /// where `settings` puts them: natively, it resolves the mounts'
    /// directories and starts the I/O thread; on web, it works out the data
    /// URL and the cart's storage names.
    ///
    /// # Errors
    ///
    /// Returns which part of `identity` can't name a folder. Natively, also
    /// returns which directory couldn't be worked out from its settings, or
    /// that the I/O thread couldn't start. No directory has to exist yet: a
    /// read from a missing one is [`FilesError::NotFound`]. On web, any
    /// other problem shows up as each operation's error instead.
    pub fn new(identity: &FilesIdentity, settings: FilesSettings) -> Result<Self, FilesStartError> {
        identity.check()?;
        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        let backend = Backend::new(native::resolve::ResolvedDirs::from_settings(identity, settings)?)
            .map_err(FilesStartError::Thread)?;
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        let backend = Backend::new(web::resolve::ResolvedWeb::from_settings(identity, &settings));
        Ok(Self { backend: Arc::new(backend) })
    }

    /// Returns a handle that reaches these files without keeping them alive.
    #[must_use]
    pub fn downgrade(&self) -> WeakFiles {
        WeakFiles { backend: Arc::downgrade(&self.backend) }
    }

    /// Reads the whole file at `path`, in either mount.
    ///
    /// Dropping the future before the read starts cancels it.
    ///
    /// # Errors
    ///
    /// The future resolves to:
    ///
    /// - [`FilesError::NotFound`] if nothing exists at `path`. Natively the
    ///   case must match exactly, and a path that differs only in case comes
    ///   with the path as it exists as a hint. On web, whether case matters
    ///   is up to the browser's storage and the server.
    /// - [`FilesError::InvalidPath`] if `path` names no mount, climbs above
    ///   the root, or holds `\` or `:`.
    /// - [`FilesError::Failed`] if the platform couldn't read it.
    pub fn read_bytes(&self, path: impl AsRef<Path>) -> impl Future<Output = FilesResult<Vec<u8>>> + Send + 'static {
        self.backend.read_bytes(path)
    }

    /// Reads the bytes in `range` of the file at `path`, in either mount, for
    /// a file that's of use before all of it is there, or that never is.
    ///
    /// A range past the end isn't an error: it gives as many bytes as there
    /// are, which can be none, so a file's first few KiB can be asked for
    /// without knowing its length. An empty range only gives the length.
    ///
    /// Each read opens the file again, so one that's replaced between two of
    /// them can give parts that don't belong together. A
    /// [`file_length`](PartialRead::file_length) that changed is a sign of it.
    ///
    /// On web, `/data/` needs a server that takes range requests. One that
    /// doesn't sends the whole file, which is cut to `range` here: the result
    /// is the same, but nothing is saved. That also goes for a server on
    /// another origin that doesn't expose its `Content-Range` header, which
    /// is asked a second time for all of it.
    ///
    /// Dropping the future before the read starts cancels it.
    ///
    /// # Errors
    ///
    /// The future resolves to the errors of
    /// [`read_bytes`](Self::read_bytes).
    pub fn read_range(
        &self,
        path: impl AsRef<Path>,
        range: Range<u64>,
    ) -> impl Future<Output = FilesResult<PartialRead>> + Send + 'static {
        self.backend.read_range(path, range)
    }

    /// Reads the whole file at `path` as UTF-8 text.
    ///
    /// # Errors
    ///
    /// The future resolves to the errors of
    /// [`read_bytes`](Self::read_bytes), or, for text that isn't valid
    /// UTF-8, to [`FilesError::Failed`] holding an I/O error of kind
    /// [`InvalidData`](std::io::ErrorKind::InvalidData), as
    /// `std::fs::read_to_string` reports it.
    pub fn read_string(&self, path: impl AsRef<Path>) -> impl Future<Output = FilesResult<String>> + Send + 'static {
        let full = path.as_ref().normalize();
        let read = self.backend.read_bytes(path);
        async move { String::from_utf8(read.await?).map_err(|error| FilesError::failed(full, invalid_utf8(error))) }
    }

    /// Writes `data` as the whole file at `path`, which must be in a
    /// writable mount, replacing any file there. Takes anything that becomes
    /// bytes, text included: a `String` or `Vec<u8>` moves in without a copy.
    ///
    /// The file changes all at once when the write completes; one that's
    /// interrupted leaves the earlier file as it was. Missing directories on
    /// the way are created. Dropping the future doesn't cancel the write,
    /// since a cart that asked to save expects the save to happen.
    ///
    /// # Errors
    ///
    /// The future resolves to [`FilesError::InvalidPath`] if `path` is
    /// invalid as for [`read_bytes`](Self::read_bytes), or isn't in `/save/`;
    /// natively, to [`FilesError::NotFound`], with a hint, if a file or
    /// directory on the way differs from `path` only in case, rather than
    /// making a second one; or to [`FilesError::Failed`] if the platform couldn't write it,
    /// such as when the storage is full.
    pub fn write_bytes(
        &self,
        path: impl AsRef<Path>,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<()>> + Send + 'static {
        self.backend.write_bytes(path, data)
    }

    /// Reads the cart's NVRAM from storage, or `None` if it was never
    /// written. It reads storage on every call; a cart that reads it often
    /// keeps its own copy.
    ///
    /// # Errors
    ///
    /// Returns [`NvramError::Failed`] if the platform couldn't read it: the
    /// file couldn't be read natively, or on web `localStorage` is
    /// unavailable or holds something that isn't what GEEB wrote.
    pub fn read_nvram(&self) -> Result<Option<Vec<u8>>, NvramError> {
        self.backend.read_nvram()
    }

    /// Reads the cart's NVRAM as UTF-8 text, or `None` if it was never
    /// written.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`read_nvram`](Self::read_nvram), or, for text
    /// that isn't valid UTF-8, [`NvramError::Failed`] holding an I/O error of
    /// kind [`InvalidData`](std::io::ErrorKind::InvalidData), as
    /// [`read_string`](Self::read_string) does.
    pub fn read_nvram_string(&self) -> Result<Option<String>, NvramError> {
        self.backend
            .read_nvram()?
            .map(|bytes| String::from_utf8(bytes).map_err(|error| NvramError::Failed(invalid_utf8(error))))
            .transpose()
    }

    /// Writes `data` as the cart's NVRAM, replacing it, and returns once
    /// it's stored, so it's safe in a checkpoint. Takes anything that's
    /// bytes, text included, as `std::fs::write` does. A write that fails
    /// leaves the earlier NVRAM as it was.
    ///
    /// # Errors
    ///
    /// Returns [`NvramError::TooLarge`] if `data` is over [`NVRAM_CAP`],
    /// which is a bug in the cart, or [`NvramError::Failed`] if the platform
    /// couldn't store it, such as when the browser's storage quota is full.
    pub fn write_nvram(&self, data: impl AsRef<[u8]>) -> Result<(), NvramError> {
        self.backend.write_nvram(data)
    }

    /// Writes `data` for the user rather than the cart, outside the VFS, as a
    /// file named after `name` with `extension`, and returns where it went.
    /// It's for `geeb`'s captures, so carts don't see it.
    ///
    /// Only the last component of `name` is kept, so it can't leave the
    /// capture directory. Natively the file goes into the capture directory
    /// as `name.extension`, or `name-2.extension` and so on if that's taken,
    /// written atomically on the I/O thread in order with the other writes.
    /// On web it's offered as a download, which the browser renames if it
    /// needs to. `extension` is a plain extension without the dot, such as
    /// `png`.
    ///
    /// # Errors
    ///
    /// The future resolves to [`FilesError::Failed`], naming the file, if
    /// the capture directory already holds too many captures of that name,
    /// the platform couldn't write it, or on web the browser couldn't offer
    /// the download.
    #[doc(hidden)]
    pub fn write_capture(
        &self,
        name: &str,
        extension: &str,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<String>> + Send + 'static {
        self.backend.write_capture(name, extension, data)
    }
}

/// Returns the error for text that isn't valid UTF-8: an I/O error of kind
/// `InvalidData`, as `std::fs::read_to_string` gives.
fn invalid_utf8(error: std::string::FromUtf8Error) -> PlatformError {
    PlatformError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

mod native;
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
use native::backend::FilesNativeBackend as Backend;
pub use native::{DirBaseNative, FilesNativeSettings};

mod web;
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use web::backend::FilesWebBackend as Backend;
pub use web::{DirBaseWeb, FilesWebSettings};

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Returns an identity with these parts.
    pub(crate) fn identity(qualifier: &str, organization: &str, application: &str) -> FilesIdentity {
        FilesIdentity {
            qualifier: qualifier.to_owned(),
            organization: organization.to_owned(),
            application: application.to_owned(),
        }
    }

    /// Returns the part `identity`'s check rejects, if it does.
    fn rejected(identity: &FilesIdentity) -> Option<&'static str> {
        match identity.check() {
            Ok(()) => None,
            Err(FilesStartError::InvalidIdentity { part, .. }) => Some(part),
            Err(other) => panic!("expected an invalid identity, got {other:?}"),
        }
    }

    #[test]
    fn a_full_identity_or_an_application_alone_is_accepted() {
        assert_eq!(rejected(&identity("moe", "notvery", "blackout")), None);
        assert_eq!(rejected(&identity("", "", "Bar App")), None);
    }

    #[test]
    fn an_empty_application_is_rejected() {
        assert_eq!(rejected(&identity("moe", "notvery", "")), Some("application"));
        assert_eq!(rejected(&identity("moe", "notvery", " \t ")), Some("application"));
    }

    #[test]
    fn a_part_that_would_leave_its_folder_is_rejected() {
        assert_eq!(rejected(&identity("moe", "notvery", "../x")), Some("application"));
        assert_eq!(rejected(&identity("moe", "..", "blackout")), Some("organization"));
        assert_eq!(rejected(&identity("moe", "a\\b", "blackout")), Some("organization"));
        assert_eq!(rejected(&identity("c:", "notvery", "blackout")), Some("qualifier"));
    }
}
