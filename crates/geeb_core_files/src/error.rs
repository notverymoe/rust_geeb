//! The errors the cart's files report, by what a cart would do about them.

use crate::path::PathBuf;

/// The result of a file operation: the value, or why it failed.
pub type FilesResult<T> = Result<T, FilesError>;

/// Why a file couldn't be read or written, by what a cart would do about it:
/// carry on without the file, fix the cart, or report a failure.
///
/// Each variant names the path, normalised. The detail sits in the inner
/// enums, which can grow without breaking a cart's `match` on these three.
#[derive(Debug, thiserror::Error)]
pub enum FilesError {
    /// Nothing exists at the path: natively, with exactly this case. On
    /// web, case is up to the browser's storage and the server, and a
    /// missing file's 404 is reported here too.
    #[error("{} not found{}", path.as_str(), hint.as_ref().map_or_else(String::new, |hint| format!("; did you mean {}?", hint.as_str())))]
    NotFound {
        /// The path.
        path: PathBuf,

        /// A path that differs only in case, if one exists. Only native
        /// gives one.
        hint: Option<PathBuf>,
    },

    /// The path can't be used as asked, which is a bug in the cart.
    #[error("{} can't be used: {reason}", path.as_str())]
    InvalidPath {
        /// The path.
        path: PathBuf,

        /// What's wrong with it. It's part of the message, so it isn't also
        /// the error's source.
        reason: InvalidPathReason,
    },

    /// The platform failed to read or write the file.
    #[error("{} couldn't be accessed", path.as_str())]
    Failed {
        /// The path.
        path: PathBuf,

        /// What the platform reported.
        #[source]
        source: PlatformError,
    },
}

impl FilesError {
    /// Returns [`FilesError::InvalidPath`] for `path`, for `reason`.
    pub(crate) const fn invalid(path: PathBuf, reason: InvalidPathReason) -> Self {
        Self::InvalidPath { path, reason }
    }

    /// Returns [`FilesError::Failed`] for `path`, with the platform's error.
    pub(crate) fn failed(path: PathBuf, source: impl Into<PlatformError>) -> Self {
        Self::Failed { path, source: source.into() }
    }
}

/// How a path was invalid.
#[derive(Debug, Clone, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidPathReason {
    /// The first component isn't a mount, or the path is only a mount.
    #[error("it names no file in a mount; paths start with /data/ or /save/")]
    UnknownMount,

    /// It climbs above the VFS root through `..`.
    #[error("it climbs above the VFS root")]
    EscapesRoot,

    /// A component holds `\`, which Windows reads as a separator, or `:`,
    /// which it reads as a drive or a stream.
    #[error("component {0:?} holds `\\` or `:`")]
    InvalidComponent(String),

    /// It's in a read-only mount, such as `/data/`, and was written.
    #[error("it's in a read-only mount")]
    ReadOnly,
}

/// What the platform reported when a read or write failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PlatformError {
    /// The native filesystem's error.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// On web, the server answered with a status other than success or 404,
    /// which is reported as not found.
    #[error("the server answered HTTP {0}")]
    Http(u16),

    /// On web, the request failed before any response: a network error, or
    /// one the browser blocked, such as CORS. Holds the browser's
    /// description, since its error value isn't `Send`.
    #[error("the request failed: {0}")]
    Network(String),

    /// On web, the browser's storage failed: `localStorage` or the origin's
    /// private file system is unavailable or blocked, full, or holds
    /// something that isn't what GEEB wrote.
    #[error("storage failed: {0}")]
    Storage(String),

    /// On web, the browser couldn't offer a capture as a download.
    #[error("the download failed: {0}")]
    Download(String),
}

/// Why the cart's files couldn't be set up at startup.
#[derive(Debug, thiserror::Error)]
pub enum FilesStartError {
    /// A mount's or the capture directory couldn't be worked out from its
    /// settings: there's no per-user data directory (no home directory), the
    /// executable's or the working directory is unknown, or an absolute path
    /// was given where a relative one was expected, or the reverse.
    #[error("couldn't work out the {mount} directory from {base:?} and {dir:?}")]
    Unresolved {
        /// The mount, `data` or `save`, or `capture`.
        mount: &'static str,

        /// The base the directory was relative to.
        base: crate::DirBaseNative,

        /// The directory, relative to the base or absolute.
        dir: std::path::PathBuf,
    },

    /// A part of the cart's identity can't name a folder: the application is
    /// empty, or a part is `.` or `..` or holds `/`, `\` or `:`, which would
    /// put the cart's files outside its own directory.
    #[error("the identity's {part} {value:?} can't name a folder: {reason}")]
    InvalidIdentity {
        /// The part: `qualifier`, `organization` or `application`.
        part: &'static str,

        /// The part as given.
        value: String,

        /// What's wrong with it.
        reason: &'static str,
    },

    /// The background thread that does file I/O couldn't be started.
    #[error("couldn't start the files I/O thread")]
    Thread(#[source] std::io::Error),
}

/// Why the cart's NVRAM couldn't be read or written.
#[derive(Debug, thiserror::Error)]
pub enum NvramError {
    /// The NVRAM was larger than [`NVRAM_CAP`](crate::NVRAM_CAP), which is
    /// a bug in the cart: anything that large belongs in `/save/`.
    #[error("NVRAM of {size} bytes is over the {cap}-byte cap; larger state belongs in /save/")]
    TooLarge {
        /// The NVRAM's size in bytes.
        size: usize,

        /// The cap.
        cap: usize,
    },

    /// The platform failed to read or write it.
    #[error("NVRAM couldn't be accessed")]
    Failed(#[source] PlatformError),
}

impl NvramError {
    /// Returns [`NvramError::TooLarge`] if `data` is over the cap.
    pub(crate) const fn check_size(data: &[u8]) -> Result<(), Self> {
        if data.len() > crate::NVRAM_CAP {
            return Err(Self::TooLarge { size: data.len(), cap: crate::NVRAM_CAP });
        }
        Ok(())
    }
}
