//! The native side: where the mounts' directories are, and the backend
//! that reads and writes them on its own I/O thread.

use std::path::PathBuf;

/// What a native mount's directory is relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DirBaseNative {
    /// The per-user data directory, from the cart's identity. When Cargo
    /// runs the cart, `appdata/<application>/` beside the executable in
    /// `target` instead, so development saves stay apart.
    AppData,

    /// The directory holding the executable. When Cargo runs the cart, the
    /// cart's package directory instead, where its data is.
    Executable,

    /// The working directory.
    Working,

    /// Nothing: the directory is an absolute path.
    Absolute,
}

/// Where the native mounts' directories are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesNativeSettings {
    /// What `/data/`'s directory is relative to.
    pub data_base: DirBaseNative,

    /// `/data/`'s directory, relative to its base.
    pub data_dir: PathBuf,

    /// What `/save/`'s directory is relative to.
    pub save_base: DirBaseNative,

    /// `/save/`'s directory, relative to its base. The NVRAM file sits
    /// beside it.
    pub save_dir: PathBuf,

    /// What the capture directory is relative to.
    pub capture_base: DirBaseNative,

    /// The capture directory, relative to its base: where `geeb`'s captures
    /// go. It isn't a mount, since they're written for the user, and carts
    /// never read them back.
    pub capture_dir: PathBuf,
}

impl Default for FilesNativeSettings {
    fn default() -> Self {
        Self {
            data_base: DirBaseNative::Executable,
            data_dir: PathBuf::from("data/"),
            save_base: DirBaseNative::AppData,
            save_dir: PathBuf::from("save/"),
            capture_base: DirBaseNative::Working,
            capture_dir: PathBuf::from("captures/"),
        }
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod resolve;

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod backend;

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod case;

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod capture;

#[cfg(all(test, not(all(target_family = "wasm", target_os = "unknown"))))]
pub(crate) mod testing;
