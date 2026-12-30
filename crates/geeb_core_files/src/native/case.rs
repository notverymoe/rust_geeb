//! Checking that a path's case matches what's on disk exactly.
//!
//! A wrong-case path fails on case-sensitive filesystems and on most web
//! hosts, but opens on case-insensitive ones (Windows, macOS, ext4 folders
//! with casefold). Checking every component against its directory's entries
//! makes a path behave the same on every native platform, and since `/data/`
//! is the same folder on web, a native run catches a wrong-case path before
//! it reaches a host. Web itself doesn't check.

use std::{fs, io};

use crate::path::{Component, Path, PathBuf};

/// What [`check_case`] found for a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaseCheck {
    /// Every component exists with exactly this case.
    Exact,

    /// A component doesn't exist in any case. Every component before it
    /// matched exactly, so creating the path gives it exactly this case.
    Missing,

    /// A component exists only with different case. Holds the path within
    /// the root with that component's case as it is on disk, and the
    /// components after it as given.
    Mismatch(PathBuf),
}

/// Compares each component of `within`, a normalised path relative to
/// `root`, with the entries of the directory holding it.
///
/// The root itself isn't checked, since it comes from the settings, not from
/// a VFS path. A directory that doesn't exist, or a component that's a file
/// with more components after it, counts as missing.
///
/// # Errors
///
/// Returns the I/O error if a directory exists but can't be listed.
pub(crate) fn check_case(root: &std::path::Path, within: &Path) -> io::Result<CaseCheck> {
    let mut dir = root.to_path_buf();
    let mut corrected = PathBuf::new();
    let mut components = within.components();
    while let Some(component) = components.next() {
        // A normalised path within a mount has only normal components.
        let Component::Normal(name) = component else {
            continue;
        };
        match find_entry(&dir, name)? {
            Entry::Exact => {}
            Entry::OtherCase(actual) => {
                corrected.push(actual);
                // Joining an empty rest would add a trailing `/`.
                let rest = components.as_relative_path();
                if !rest.as_str().is_empty() {
                    corrected.push(rest);
                }
                return Ok(CaseCheck::Mismatch(corrected));
            }
            Entry::None => return Ok(CaseCheck::Missing),
        }
        dir.push(name);
        corrected.push(name);
    }
    Ok(CaseCheck::Exact)
}

/// What [`find_entry`] found for one component.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    /// An entry with exactly the component's name.
    Exact,

    /// No exact entry, but one whose name differs only in case.
    OtherCase(String),

    /// No entry in any case.
    None,
}

/// Looks for `name` among `dir`'s entries.
///
/// An exact match wins over one in other case, which only a case-sensitive
/// filesystem can hold beside it. Names that aren't UTF-8 are skipped, since
/// no VFS path can name them. Case is compared through Unicode lowercasing,
/// which is close to, but not exactly, what each filesystem folds.
fn find_entry(dir: &std::path::Path, name: &str) -> io::Result<Entry> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // The directory is missing, or is a file, so nothing is in it.
        Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {
            return Ok(Entry::None);
        }
        Err(error) => return Err(error),
    };
    let folded = name.to_lowercase();
    let mut other_case = None;
    for entry in entries {
        let file_name = entry?.file_name();
        let Some(entry_name) = file_name.to_str() else {
            continue;
        };
        if entry_name == name {
            return Ok(Entry::Exact);
        }
        if other_case.is_none() && entry_name.to_lowercase() == folded {
            other_case = Some(entry_name.to_owned());
        }
    }
    Ok(other_case.map_or(Entry::None, Entry::OtherCase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::testing::TempDir;

    /// Checks `within` against `root`.
    fn check(root: &TempDir, within: &str) -> CaseCheck {
        check_case(&root.0, Path::new(within)).expect("lists the directories")
    }

    #[test]
    fn a_path_is_exact_in_another_case_or_missing() {
        let root = TempDir::new(&[("textures/Door.png", b""), ("Models/door.gltf", b""), ("door.png", b"")]);
        for (within, corrected) in [
            ("textures/Door.png", Some("textures/Door.png")),
            ("textures/door.png", Some("textures/Door.png")),
            ("models/door.gltf", Some("Models/door.gltf")),
            ("textures/window.png", None),
            ("sounds/door.ogg", None),
            // A file has nothing in it.
            ("door.png/inside", None),
        ] {
            match (check(&root, within), corrected) {
                (CaseCheck::Exact, Some(corrected)) => assert_eq!(within, corrected),
                // As strings, since paths compare by component and would hide a
                // stray trailing `/`.
                (CaseCheck::Mismatch(found), Some(corrected)) => {
                    assert_ne!(within, corrected);
                    assert_eq!(found.as_str(), corrected);
                }
                (CaseCheck::Missing, None) => {}
                (found, _) => panic!("{within}: {found:?}"),
            }
        }
    }

    #[test]
    fn a_missing_root_leaves_everything_missing() {
        let root = TempDir::new(&[]);
        fs::remove_dir_all(&root.0).expect("removes the root");
        assert_eq!(check(&root, "slot1"), CaseCheck::Missing);
    }

    /// Only a case-sensitive filesystem can hold both names, which the
    /// temporary directory is on Linux.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_exact_match_wins_over_other_case() {
        let root = TempDir::new(&[("Door.png", b""), ("door.png", b"")]);
        assert_eq!(check(&root, "door.png"), CaseCheck::Exact);
    }
}
