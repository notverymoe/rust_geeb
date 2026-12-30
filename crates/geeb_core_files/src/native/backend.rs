//! The native backend: reads and writes on one I/O thread, in the order
//! asked, with exact case and atomic writes; NVRAM on the caller's thread.

use crate::{
    FilesError, FilesResult, InvalidPathReason, NvramError, PartialRead, PlatformError,
    native::{
        capture,
        case::{CaseCheck, check_case},
        resolve::ResolvedDirs,
    },
    oneshot,
    path::{CheckedPath, Mount, Path, PathBuf},
};

use std::path::PathBuf as StdPathBuf;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path as StdPath,
    sync::mpsc,
    thread::{self, JoinHandle},
};

/// The native backend: file reads and writes, captures included, run on a
/// background I/O thread, so none blocks the thread that polls it, and they
/// happen in the order they were asked. NVRAM runs on the caller's thread,
/// since it's synchronous by design.
#[derive(Debug)]
pub(crate) struct FilesNativeBackend {
    /// The directories, worked out at startup.
    resolved: ResolvedDirs,

    /// The NVRAM file: beside the save directory, named after it, so no
    /// `/save/` path can reach it and each save directory has its own.
    nvram: StdPathBuf,

    /// The I/O thread's queue. Taken on drop, which ends the thread's loop.
    queue: Option<mpsc::Sender<Request>>,

    /// The I/O thread, joined on drop.
    io_thread: Option<JoinHandle<()>>,
}

/// One job for the I/O thread: what to do, and where to answer.
#[derive(Debug)]
enum Request {
    /// Read the file at `checked`, under `root`: the bytes in `range`, or all
    /// of them.
    Read {
        root: StdPathBuf,
        checked: CheckedPath,
        range: Option<Range<u64>>,
        reply: oneshot::Sender<FilesResult<PartialRead>>,
    },

    /// Write `data` as the file at `checked`, under `root`.
    Write { root: StdPathBuf, checked: CheckedPath, data: Vec<u8>, reply: oneshot::Sender<FilesResult<()>> },

    /// Write `data` into the capture directory `dir`, under the first free
    /// numbered name for `stem` and `extension`.
    Capture {
        dir: StdPathBuf,
        stem: String,
        extension: String,
        data: Vec<u8>,
        reply: oneshot::Sender<FilesResult<String>>,
    },
}

impl FilesNativeBackend {
    /// Creates the backend over `resolved`, and starts its I/O thread.
    ///
    /// # Errors
    ///
    /// Returns the error if the thread can't be started.
    pub(crate) fn new(resolved: ResolvedDirs) -> io::Result<Self> {
        let (queue, requests) = mpsc::channel();
        let io_thread =
            thread::Builder::new().name("geeb-files-io".to_owned()).spawn(move || Self::run_io_thread(requests))?;
        let nvram = nvram_path(&resolved.save);
        Ok(Self { resolved, nvram, queue: Some(queue), io_thread: Some(io_thread) })
    }

    /// The I/O thread: does each job in the order it was asked, until the
    /// backend drops its end of the queue.
    fn run_io_thread(requests: mpsc::Receiver<Request>) {
        for request in requests {
            match request {
                Request::Read { root, checked, range, reply } => {
                    // A read whose future was dropped is cancelled: skip it
                    // rather than read a file for nobody.
                    if !reply.is_closed() {
                        reply.send(Self::do_read(root, checked, range));
                    }
                }
                // A write goes ahead even if its future was dropped.
                Request::Write { root, checked, data, reply } => reply.send(Self::do_write_bytes(root, checked, &data)),
                // So does a capture.
                Request::Capture { dir, stem, extension, data, reply } => {
                    reply.send(capture::write_capture(&dir, &stem, &extension, &data));
                }
            }
        }
    }

    /// Reads the file at `checked` under `root`, its mount's directory,
    /// checking that its case matches `checked` exactly: the bytes in `range`,
    /// or all of them. It blocks, so only the I/O thread calls it.
    fn do_read(root: StdPathBuf, checked: CheckedPath, range: Option<Range<u64>>) -> FilesResult<PartialRead> {
        let native = checked.within.to_path(&root);
        match check_case(&root, &checked.within) {
            Ok(CaseCheck::Exact) => { /* Exists */ }
            Ok(CaseCheck::Missing) => return Err(FilesError::NotFound { path: checked.full, hint: None }),
            Ok(CaseCheck::Mismatch(relative_path_buf)) => {
                let hint = checked.in_mount(&relative_path_buf);
                return Err(FilesError::NotFound { path: checked.full, hint: Some(hint) });
            }
            Err(source) => return Err(FilesError::failed(checked.full, source)),
        }

        let read = match range {
            Some(range) => read_part(&native, range),
            None => fs::read(native).map(|bytes| PartialRead { file_length: bytes.len() as u64, bytes }),
        };
        read.map_err(|source| FilesError::failed(checked.full, source))
    }

    /// Writes `data` as the file at `checked` under `root`, refusing a path
    /// that differs only in case from one that exists. It blocks, so only
    /// the I/O thread calls it.
    fn do_write_bytes(root: StdPathBuf, checked: CheckedPath, data: &[u8]) -> FilesResult<()> {
        match check_case(&root, &checked.within) {
            Ok(CaseCheck::Exact) => { /* Exists */ }
            Ok(CaseCheck::Missing) => { /* No case mixup, ignore we'll create it */ }
            Ok(CaseCheck::Mismatch(relative_path_buf)) => {
                let hint = checked.in_mount(&relative_path_buf);
                return Err(FilesError::NotFound { path: checked.full, hint: Some(hint) });
            }
            Err(source) => return Err(FilesError::failed(checked.full, source)),
        }

        let native = checked.within.to_path(&root);
        write_atomically(&native, data).map_err(|source| FilesError::failed(checked.full, source))
    }

    /// Returns the resolved directory of `checked`'s mount.
    fn resolve_root(&self, checked: &CheckedPath) -> &StdPath {
        match checked.mount {
            Mount::Data => self.resolved.data.as_ref(),
            Mount::Save => self.resolved.save.as_ref(),
        }
    }

    /// Queues `request` for the I/O thread, and returns whether it was
    /// queued: it isn't if the thread has stopped.
    fn queue(&self, request: Request) -> bool {
        self.queue.as_ref().is_some_and(|queue| queue.send(request).is_ok())
    }
}

/// Returns where the NVRAM lives for the save directory `save`: a file beside it,
/// named after it, as `save.nvram` beside `save/`.
fn nvram_path(save: &StdPath) -> StdPathBuf {
    let mut name = save.file_name().map_or_else(|| "save".into(), ToOwned::to_owned);
    name.push(".nvram");
    save.parent().map_or_else(|| StdPathBuf::from(&name), |parent| parent.join(&name))
}

/// Reads the bytes in `range` of the file at `path`, or as many as it has of
/// them.
fn read_part(path: &StdPath, range: Range<u64>) -> io::Result<PartialRead> {
    let mut file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        // It opens on Unix, and only a read would fail.
        return Err(io::ErrorKind::IsADirectory.into());
    }
    let file_length = metadata.len();
    // Within the file, so a range from a damaged one can't ask for more memory
    // than the file takes.
    let length = range.end.min(file_length).saturating_sub(range.start);
    let mut bytes = Vec::new();
    if length > 0 {
        bytes.reserve_exact(usize::try_from(length).map_err(|_| io::ErrorKind::FileTooLarge)?);
        file.seek(SeekFrom::Start(range.start))?;
        file.take(length).read_to_end(&mut bytes)?;
    }
    Ok(PartialRead { bytes, file_length })
}

/// Writes `data` as the file at `path`, all at once: into a temporary file
/// beside it, flushed to disk, then renamed over it. An interrupted write
/// leaves the earlier file as it was. Missing directories are created.
pub(crate) fn write_atomically(path: &StdPath, data: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = StdPathBuf::from(temp);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::File::create(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)?;
    // The rename itself is only durable once the directory is flushed too.
    // Windows can't open a directory as a file, and commits renames itself.
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// The error for a job the I/O thread can't answer, having stopped.
fn io_thread_stopped(path: PathBuf) -> FilesError {
    FilesError::failed(path, io::Error::other("the I/O thread has stopped"))
}

impl Drop for FilesNativeBackend {
    fn drop(&mut self) {
        // Dropping the queue ends the thread's loop once it has done the
        // jobs already queued; reads whose futures are gone are skipped.
        self.queue.take();
        if let Some(io_thread) = self.io_thread.take()
            && io_thread.join().is_err()
        {
            log::error!("The files I/O thread panicked");
        }
    }
}

impl FilesNativeBackend {
    /// [`Files::read_bytes`](crate::Files::read_bytes): queues the read for
    /// the I/O thread, which checks the case and reads the file.
    pub(crate) fn read_bytes(
        &self,
        path: impl AsRef<Path>,
    ) -> impl Future<Output = FilesResult<Vec<u8>>> + Send + 'static {
        let read = self.read(path.as_ref(), None);
        async move { Ok(read.await?.bytes) }
    }

    /// [`Files::read_range`](crate::Files::read_range): queues the read for
    /// the I/O thread, which seeks to the range.
    pub(crate) fn read_range(
        &self,
        path: impl AsRef<Path>,
        range: Range<u64>,
    ) -> impl Future<Output = FilesResult<PartialRead>> + Send + 'static {
        self.read(path.as_ref(), Some(range))
    }

    /// Queues a read of the bytes in `range` of the file at `path`, or of all
    /// of them.
    fn read(
        &self,
        path: &Path,
        range: Option<Range<u64>>,
    ) -> impl Future<Output = FilesResult<PartialRead>> + Send + use<> {
        // Check the path and queue the read now. The future only waits for
        // the I/O thread's answer, so polling it never blocks. A bad path
        // comes out of the first poll.
        let queued = CheckedPath::try_new(path).and_then(|checked| {
            let full = checked.full.clone();
            let (reply, response) = oneshot::channel();
            let root = self.resolve_root(&checked).to_path_buf();
            if self.queue(Request::Read { root, checked, range, reply }) {
                Ok((full, response))
            } else {
                Err(io_thread_stopped(full))
            }
        });
        async move {
            let (full, response) = queued?;
            // `None` means the I/O thread dropped the request unanswered,
            // which it only does if it panicked.
            response.await.unwrap_or_else(|| Err(io_thread_stopped(full)))
        }
    }

    /// [`Files::write_bytes`](crate::Files::write_bytes): queues the write
    /// for the I/O thread, which checks the case and writes the file
    /// atomically.
    pub(crate) fn write_bytes(
        &self,
        path: impl AsRef<Path>,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<()>> + Send + 'static {
        // As for reads: check and queue now, and the future only waits.
        let data = data.into();
        let queued = CheckedPath::try_new(path.as_ref()).and_then(|checked| {
            if checked.mount != Mount::Save {
                return Err(FilesError::invalid(checked.full, InvalidPathReason::ReadOnly));
            }
            let full = checked.full.clone();
            let (reply, response) = oneshot::channel();
            let root = self.resolve_root(&checked).to_path_buf();
            if self.queue(Request::Write { root, checked, data, reply }) {
                Ok((full, response))
            } else {
                Err(io_thread_stopped(full))
            }
        });
        async move {
            let (full, response) = queued?;
            response.await.unwrap_or_else(|| Err(io_thread_stopped(full)))
        }
    }

    /// [`Files::write_capture`](crate::Files::write_capture): queues the
    /// capture for the I/O thread, which numbers and writes it.
    pub(crate) fn write_capture(
        &self,
        name: &str,
        extension: &str,
        data: impl Into<Vec<u8>>,
    ) -> impl Future<Output = FilesResult<String>> + Send + 'static {
        // Name it now; the I/O thread numbers it, since only it can see
        // which names are free without racing another write.
        let stem = crate::capture::capture_stem(name, extension);
        let first = PathBuf::from(crate::capture::numbered_name(&stem, extension, 1));
        let (reply, response) = oneshot::channel();
        let dir = self.resolved.capture.clone();
        let request = Request::Capture { dir, stem, extension: extension.to_owned(), data: data.into(), reply };
        let queued = if self.queue(request) { Ok(response) } else { Err(io_thread_stopped(first.clone())) };
        async move { queued?.await.unwrap_or_else(|| Err(io_thread_stopped(first))) }
    }

    /// [`Files::read_nvram`](crate::Files::read_nvram): reads the NVRAM file
    /// on the caller's thread, a missing file being `None`.
    pub(crate) fn read_nvram(&self) -> Result<Option<Vec<u8>>, NvramError> {
        match fs::read(&self.nvram) {
            Ok(data) => Ok(Some(data)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(NvramError::Failed(PlatformError::Io(error))),
        }
    }

    /// [`Files::write_nvram`](crate::Files::write_nvram): writes the NVRAM
    /// file atomically on the caller's thread, bypassing the queue, so it's
    /// stored before this returns.
    pub(crate) fn write_nvram(&self, data: impl AsRef<[u8]>) -> Result<(), NvramError> {
        let data = data.as_ref();
        NvramError::check_size(data)?;
        write_atomically(&self.nvram, data).map_err(|error| NvramError::Failed(PlatformError::Io(error)))
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use super::*;
    use crate::{oneshot::block_on, poll::poll_once};

    /// A data and a save directory under the system's temporary directory,
    /// removed on drop.
    struct TempRoots(StdPathBuf);

    impl TempRoots {
        /// Creates both directories, named for this process and `name`, with
        /// `files` written under the data directory.
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let dir = std::env::temp_dir().join(format!("geeb-files-backend-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            for (file, contents) in files {
                let path = dir.join("data").join(file);
                fs::create_dir_all(path.parent().expect("a file has a parent")).expect("creates the directories");
                fs::write(&path, contents).expect("writes the file");
            }
            fs::create_dir_all(dir.join("save")).expect("creates the save directory");
            Self(dir)
        }

        /// Returns a backend over these directories.
        fn backend(&self) -> FilesNativeBackend {
            let resolved =
                ResolvedDirs { data: self.0.join("data"), save: self.0.join("save"), capture: self.0.join("captures") };
            FilesNativeBackend::new(resolved).expect("starts the I/O thread")
        }

        /// Returns the public facade over a backend on these directories.
        fn files(&self) -> crate::Files {
            crate::Files { backend: std::sync::Arc::new(self.backend()) }
        }
    }

    impl Drop for TempRoots {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_read_returns_the_file_through_the_io_thread() {
        let roots = TempRoots::new("read", &[("textures/door.png", b"door")]);
        let backend = roots.backend();
        let bytes = block_on(backend.read_bytes("/data/textures/door.png")).expect("reads the file");
        assert_eq!(bytes, b"door");
    }

    #[test]
    fn a_range_gives_those_bytes_and_the_files_length() {
        let roots = TempRoots::new("range", &[("level.txt", b"0123456789")]);
        let backend = roots.backend();
        for (range, expected) in [
            (0..4, "0123"),
            (4..10, "456789"),
            (8..100, "89"),
            (0..u64::MAX, "0123456789"),
            (10..20, ""),
            (50..60, ""),
            (3..3, ""),
        ] {
            let read = block_on(backend.read_range("/data/level.txt", range.clone())).expect("reads the file");
            let expected = PartialRead { bytes: expected.into(), file_length: 10 };
            assert_eq!(read, expected, "{range:?}");
        }
    }

    #[test]
    fn a_range_fails_as_a_whole_read_does() {
        let roots = TempRoots::new("range-errors", &[("textures/Door.png", b"door")]);
        let backend = roots.backend();
        let read = |path: &str| block_on(backend.read_range(path, 0..4));
        assert!(matches!(read("/data/missing"), Err(FilesError::NotFound { hint: None, .. })));
        assert!(matches!(read("/data/textures/door.png"), Err(FilesError::NotFound { hint: Some(_), .. })));
        assert!(matches!(read("/data/../../x"), Err(FilesError::InvalidPath { .. })));
        assert!(matches!(read("/data/textures"), Err(FilesError::Failed { .. })), "it's a directory");
    }

    #[test]
    fn a_read_in_the_wrong_case_is_not_found_with_a_hint() {
        let roots = TempRoots::new("case", &[("textures/Door.png", b"door")]);
        let backend = roots.backend();
        match block_on(backend.read_bytes("/data/textures/door.png")) {
            Err(FilesError::NotFound { hint: Some(hint), .. }) => assert_eq!(hint.as_str(), "data/textures/Door.png"),
            other => panic!("expected not found with a hint, got {other:?}"),
        }
    }

    #[test]
    fn a_bad_path_fails_without_reaching_the_io_thread() {
        let roots = TempRoots::new("bad-path", &[]);
        let backend = roots.backend();
        assert!(matches!(block_on(backend.read_bytes("/data/../../x")), Err(FilesError::InvalidPath { .. })));
    }

    #[test]
    fn polling_once_a_tick_collects_the_read() {
        let roots = TempRoots::new("poll", &[("level.txt", b"level")]);
        let backend = roots.backend();
        let mut read = pin!(backend.read_bytes("/data/level.txt"));
        // As a cart would: poll every tick until it's ready.
        let bytes = loop {
            if let Some(result) = poll_once(read.as_mut()) {
                break result.expect("reads the file");
            }
            thread::yield_now();
        };
        assert_eq!(bytes, b"level");
    }

    #[test]
    fn a_save_round_trips() {
        let roots = TempRoots::new("save", &[]);
        let backend = roots.backend();
        block_on(backend.write_bytes("/save/slots/one", b"progress".as_slice())).expect("writes the save");
        assert_eq!(block_on(backend.read_bytes("/save/slots/one")).expect("reads it back"), b"progress");
    }

    #[test]
    fn a_write_queued_before_a_read_is_seen_by_it() {
        let roots = TempRoots::new("order", &[]);
        let backend = roots.backend();
        // Both are queued before either is awaited; the I/O thread keeps
        // their order.
        let write = backend.write_bytes("/save/slot", b"new".as_slice());
        let read = backend.read_bytes("/save/slot");
        block_on(write).expect("writes the save");
        assert_eq!(block_on(read).expect("reads it"), b"new");
    }

    #[test]
    fn a_dropped_write_still_happens() {
        let roots = TempRoots::new("dropped-write", &[]);
        let backend = roots.backend();
        drop(backend.write_bytes("/save/slot", b"kept".as_slice()));
        assert_eq!(block_on(backend.read_bytes("/save/slot")).expect("reads it"), b"kept");
    }

    #[test]
    fn writing_to_data_is_refused() {
        let roots = TempRoots::new("read-only", &[]);
        let backend = roots.backend();
        match block_on(backend.write_bytes("/data/x", b"no".as_slice())) {
            Err(FilesError::InvalidPath { reason: InvalidPathReason::ReadOnly, .. }) => {}
            other => panic!("expected read-only, got {other:?}"),
        }
    }

    #[test]
    fn nvram_starts_empty_and_round_trips_beside_the_save_directory() {
        let roots = TempRoots::new("nvram", &[]);
        let backend = roots.backend();
        assert_eq!(backend.read_nvram().expect("reads nothing"), None);
        backend.write_nvram(b"look:0.5").expect("writes the NVRAM");
        assert_eq!(backend.read_nvram().expect("reads it"), Some(b"look:0.5".to_vec()));
        assert!(roots.0.join("save.nvram").is_file(), "beside save/, out of /save/'s reach");
    }

    #[test]
    fn nvram_over_64_kib_is_refused() {
        let roots = TempRoots::new("nvram-cap", &[]);
        let backend = roots.backend();
        let too_large = vec![0; 64 * 1024 + 1];
        assert!(matches!(backend.write_nvram(&too_large), Err(NvramError::TooLarge { .. })));
        backend.write_nvram(&too_large[..64 * 1024]).expect("writes exactly the cap");
    }

    #[test]
    fn nvram_that_cant_be_read_is_an_error_not_a_first_run() {
        let roots = TempRoots::new("nvram-unreadable", &[]);
        let backend = roots.backend();
        // A directory where the file should be: reading it fails, but not
        // because nothing is there.
        fs::create_dir_all(roots.0.join("save.nvram")).expect("creates the directory");
        assert!(matches!(backend.read_nvram(), Err(NvramError::Failed(_))));
    }

    #[test]
    fn dropping_the_backend_finishes_the_queued_writes() {
        let roots = TempRoots::new("drop-finishes", &[]);
        let backend = roots.backend();
        drop(backend.write_bytes("/save/slot", vec![7; 1 << 20]));
        drop(backend);
        assert_eq!(fs::read(roots.0.join("save").join("slot")).expect("reads it").len(), 1 << 20);
    }

    #[test]
    fn nvram_sits_beside_the_save_directory_named_after_it() {
        assert_eq!(
            nvram_path(StdPath::new("/home/a/.local/share/blackout/save/")),
            StdPath::new("/home/a/.local/share/blackout/save.nvram")
        );
        assert_eq!(nvram_path(StdPath::new("/tmp/x")), StdPath::new("/tmp/x.nvram"));
    }

    #[test]
    fn text_round_trips_from_a_str_and_a_string() {
        let roots = TempRoots::new("text", &[]);
        let backend = roots.files();
        block_on(backend.write_bytes("/save/a.txt", "héllo")).expect("writes a str");
        block_on(backend.write_bytes("/save/b.txt", String::from("wörld"))).expect("writes a String");
        assert_eq!(block_on(backend.read_string("/save/a.txt")).expect("reads it"), "héllo");
        assert_eq!(block_on(backend.read_string("/save/b.txt")).expect("reads it"), "wörld");
    }

    #[test]
    fn text_that_isnt_utf8_fails_as_invalid_data() {
        let roots = TempRoots::new("not-utf8", &[("bad.txt", &[0x66, 0xFF, 0x6F])]);
        let backend = roots.files();
        match block_on(backend.read_string("/data/bad.txt")) {
            Err(FilesError::Failed { path, source: PlatformError::Io(error) }) => {
                assert_eq!(path.as_str(), "data/bad.txt");
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            }
            other => panic!("expected invalid data, got {other:?}"),
        }
    }

    #[test]
    fn a_capture_goes_through_the_io_thread_into_the_capture_directory() {
        let roots = TempRoots::new("capture", &[]);
        let files = roots.files();
        let written = block_on(files.write_capture("shots/door.png", "png", b"door".as_slice())).expect("writes it");
        assert_eq!(written, roots.0.join("captures").join("door.png").display().to_string());
        assert_eq!(fs::read(roots.0.join("captures").join("door.png")).expect("reads it"), b"door");
    }

    #[test]
    fn nvram_round_trips_text_and_bytes() {
        let roots = TempRoots::new("nvram-text", &[]);
        let files = roots.files();
        assert_eq!(files.read_nvram_string().expect("reads nothing"), None);
        assert_eq!(files.read_nvram().expect("reads nothing"), None);
        files.write_nvram("look = 0.5").expect("writes a str");
        assert_eq!(files.read_nvram_string().expect("reads it"), Some("look = 0.5".to_owned()));
        assert_eq!(files.read_nvram().expect("reads it"), Some(b"look = 0.5".to_vec()));
    }

    #[test]
    fn a_weak_handle_reads_while_the_files_live() {
        let roots = TempRoots::new("weak-read", &[("level.txt", b"level")]);
        let files = roots.files();
        let weak = files.downgrade();
        let lent = weak.upgrade().expect("the files are still owned");
        assert_eq!(block_on(lent.read_bytes("/data/level.txt")).expect("reads the file"), b"level");
    }

    #[test]
    fn a_weak_handle_is_empty_once_the_files_drop() {
        let roots = TempRoots::new("weak-gone", &[]);
        let files = roots.files();
        let weak = files.downgrade();
        drop(files);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn a_write_started_through_a_weak_handle_finishes_when_the_files_drop() {
        let roots = TempRoots::new("weak-write", &[]);
        let files = roots.files();
        let lent = files.downgrade().upgrade().expect("the files are still owned");
        // Queued, then never awaited: dropping the last owner joins the I/O
        // thread, which does the queued work first.
        let _write = lent.write_bytes("/save/slot", b"kept".as_slice());
        drop(lent);
        drop(files);
        assert_eq!(fs::read(roots.0.join("save").join("slot")).expect("the write finished"), b"kept");
    }
}
