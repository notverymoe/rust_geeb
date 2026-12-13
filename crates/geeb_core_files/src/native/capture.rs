//! Writing captures natively: the first free numbered name in the capture
//! directory, written atomically.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    FilesError, FilesResult, capture::numbered_name, native::backend::write_atomically, path::PathBuf as VfsPathBuf,
};

/// The most files one capture name is numbered up to.
const MAX_NUMBER: u32 = 10_000;

/// Writes `data` into `dir` as `stem.extension`, or as `stem-2.extension` and
/// so on if that's taken, creating `dir` if needed, and returns the path
/// written.
///
/// It blocks, so only the I/O thread calls it. Being the only writer is also
/// what keeps the free name it finds free until the write lands.
pub(crate) fn write_capture(dir: &Path, stem: &str, extension: &str, data: &[u8]) -> FilesResult<String> {
    let Some(path) = numbered_path(dir, stem, extension, MAX_NUMBER, Path::exists) else {
        let reason = format!("{} already holds {MAX_NUMBER} captures named {stem}", dir.display());
        let first = VfsPathBuf::from(numbered_name(stem, extension, 1));
        return Err(FilesError::failed(first, io::Error::new(io::ErrorKind::AlreadyExists, reason)));
    };
    write_atomically(&path, data).map_err(|source| {
        let file = path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        FilesError::failed(VfsPathBuf::from(file), source)
    })?;
    Ok(path.display().to_string())
}

/// Returns the first of `stem.extension`, `stem-2.extension` and so on up to
/// the `max`th in `dir` that doesn't `exist`, or `None` if they all do.
fn numbered_path(dir: &Path, stem: &str, extension: &str, max: u32, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    (1..=max).map(|number| dir.join(numbered_name(stem, extension, number))).find(|path| !exists(path))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs};

    use super::*;

    /// Returns the path `numbered_path` picks for `door` in `shots`, with
    /// `taken` already there.
    fn pick(taken: &[&str], max: u32) -> Option<PathBuf> {
        let dir = Path::new("shots");
        let taken: HashSet<PathBuf> = taken.iter().map(|file| dir.join(file)).collect();
        numbered_path(dir, "door", "png", max, |path| taken.contains(path))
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

    #[test]
    fn captures_create_their_directory_and_never_overwrite() {
        let root = std::env::temp_dir().join(format!("geeb-files-capture-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("captures");

        let first = write_capture(&dir, "door", "png", b"one").expect("writes the first");
        let second = write_capture(&dir, "door", "png", b"two").expect("writes the second");
        assert_eq!(first, dir.join("door.png").display().to_string());
        assert_eq!(second, dir.join("door-2.png").display().to_string());
        assert_eq!(fs::read(dir.join("door.png")).expect("reads the first"), b"one");
        assert_eq!(fs::read(dir.join("door-2.png")).expect("reads the second"), b"two");

        let _ = fs::remove_dir_all(&root);
    }
}
