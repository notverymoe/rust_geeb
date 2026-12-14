//! The checks every backend applies to a path before touching anything:
//! which mount it's in, and whether it's one every platform can take.

use crate::{FilesError, FilesResult, InvalidPathReason};

// Re-export
pub use relative_path::{
    Ancestors, Component, Components, FromPathError, FromPathErrorKind, Iter, RelativePath as Path,
    RelativePathBuf as PathBuf, StripPrefixError,
};

/// A top-level directory of the VFS, each backed by a different place on
/// each platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Mount {
    /// `/data/`: the game's files, read-only.
    Data,

    /// `/save/`: the player's saves and preferences, readable and writable.
    Save,
}

impl Mount {
    /// Every mount, for looking one up by name.
    const ALL: [Self; 2] = [Mount::Data, Mount::Save];

    /// Returns the mount named `name`, or `None` if there's none. Names come
    /// only from [`name`](Self::name), so the two can't disagree.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mount| mount.name() == name)
    }

    /// Returns the mount's name: the first component of every path in it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Mount::Data => "data",
            Mount::Save => "save",
        }
    }
}

/// A path that passed [`CheckedPath::try_new`]: normalised, inside the VFS,
/// in a known mount, and with no component a platform can't take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckedPath {
    /// The mount the path is in.
    pub(crate) mount: Mount,

    /// The path within the mount, without the mount's own component.
    pub(crate) within: PathBuf,

    /// The whole normalised path, for errors.
    pub(crate) full: PathBuf,
}

impl CheckedPath {
    /// Returns `within`, a path inside this path's mount, as a whole VFS
    /// path in the same normalised form as [`full`](Self::full): joined onto
    /// the mount's name.
    #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
    pub(crate) fn in_mount(&self, within: &Path) -> PathBuf {
        PathBuf::from(self.mount.name()).join(within)
    }

    /// Normalises `path` and checks it can be read or written.
    ///
    /// The steps, in order:
    ///
    /// 1. Normalise, resolving `.` and `..`. A leading `/` is optional, so
    ///    `/data/x` and `data/x` are the same path.
    /// 2. A leading `..` left after normalising climbs above the root:
    ///    [`InvalidPathReason::EscapesRoot`].
    /// 3. The first component picks the mount. Anything else, or a path that's
    ///    only a mount, is
    ///    [`InvalidPathReason::UnknownMount`].
    /// 4. A component holding `\` or `:` is
    ///    [`InvalidPathReason::InvalidComponent`].
    ///
    /// Whether the mount can be written is left to the write, and whether the
    /// file exists, natively with exactly this case, to the backend.
    pub(crate) fn try_new(path: &Path) -> FilesResult<Self> {
        let normalized = path.normalize();
        let mut components = normalized.components();
        let mount = match components.next() {
            Some(Component::ParentDir) => return Err(FilesError::invalid(normalized, InvalidPathReason::EscapesRoot)),
            Some(Component::Normal(name)) => Mount::from_name(name),
            _ => None,
        };
        let Some(mount) = mount else {
            return Err(FilesError::invalid(normalized, InvalidPathReason::UnknownMount));
        };
        let within = components.as_relative_path().to_owned();
        if within.is_empty() {
            return Err(FilesError::invalid(normalized, InvalidPathReason::UnknownMount));
        }
        if let Some(bad) = within.components().find(|c| match c {
            Component::CurDir => false,
            Component::ParentDir => false,
            Component::Normal(c) => c.contains('\\') || c.contains(':'),
        }) {
            return Err(FilesError::invalid(normalized, InvalidPathReason::InvalidComponent(bad.as_str().to_owned())));
        }

        Ok(Self { within, mount, full: normalized })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks `path`, returning its mount and path within the mount, or why
    /// it was refused: `None` for any error but an invalid path, which no
    /// check expects.
    fn check(path: &str) -> Result<(Mount, String), Option<InvalidPathReason>> {
        match CheckedPath::try_new(Path::new(path)) {
            Ok(checked) => Ok((checked.mount, checked.within.into_string())),
            Err(FilesError::InvalidPath { reason, .. }) => Err(Some(reason)),
            Err(_) => Err(None),
        }
    }

    #[test]
    fn the_leading_slash_is_optional() {
        assert_eq!(check("/data/textures/door.png"), Ok((Mount::Data, "textures/door.png".to_owned())));
        assert_eq!(check("save/slot"), Ok((Mount::Save, "slot".to_owned())));
    }

    #[test]
    fn dots_inside_the_vfs_are_resolved() {
        assert_eq!(check("/data/./a/../b"), Ok((Mount::Data, "b".to_owned())));
        assert_eq!(check("/save/../data/x"), Ok((Mount::Data, "x".to_owned())));
    }

    #[test]
    fn climbing_above_the_root_escapes_it() {
        assert_eq!(check("/data/../../x"), Err(Some(InvalidPathReason::EscapesRoot)));
        assert_eq!(check("../save/x"), Err(Some(InvalidPathReason::EscapesRoot)));
    }

    #[test]
    fn a_path_outside_the_mounts_or_only_a_mount_names_no_file() {
        assert_eq!(check("/other/x"), Err(Some(InvalidPathReason::UnknownMount)));
        assert_eq!(check("/data"), Err(Some(InvalidPathReason::UnknownMount)));
        assert_eq!(check("/save/a/.."), Err(Some(InvalidPathReason::UnknownMount)));
        assert_eq!(check(""), Err(Some(InvalidPathReason::UnknownMount)));
    }

    #[test]
    fn a_backslash_or_a_colon_alone_makes_a_component_invalid() {
        let invalid = |component: &str| Err(Some(InvalidPathReason::InvalidComponent(component.to_owned())));
        assert_eq!(check("/save/a\\b"), invalid("a\\b"));
        assert_eq!(check("/save/dir/c:d"), invalid("c:d"));
    }
}
