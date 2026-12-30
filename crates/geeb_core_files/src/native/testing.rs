//! Files on disk for the native tests.

use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

/// A directory of its own under the system's temporary directory, removed on
/// drop.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    /// Creates one holding these files, with their parent directories.
    pub(crate) fn new(files: &[(&str, &[u8])]) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("geeb-files-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("creates the directory");
        for (file, contents) in files {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().expect("a file has a parent")).expect("creates the directories");
            fs::write(&path, contents).expect("writes the file");
        }
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
