//! The web side: where `/data/` is fetched from, and the backend over
//! `fetch`, the origin's private file system and `localStorage`.

/// Where the web backend's `/data/` comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DirBaseWeb {
    /// Relative to the page's own address.
    Relative,

    /// Under this URL, such as a CDN's.
    Remote(String),
}

/// Where the web mounts are. `/save/` and the NVRAM need no settings: they
/// live in the browser's storage, under the cart's identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesWebSettings {
    /// What `/data/`'s URL is relative to.
    pub data_base: DirBaseWeb,

    /// `/data/`'s URL, relative to its base.
    pub data_dir: String,
}

impl Default for FilesWebSettings {
    fn default() -> Self {
        Self { data_base: DirBaseWeb::Relative, data_dir: "data/".to_owned() }
    }
}

// Only the web backend uses these two, but they're pure, so their tests run
// natively too.
#[cfg(any(test, all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod encode;

#[cfg(any(test, all(target_family = "wasm", target_os = "unknown")))]
pub(crate) mod range;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) mod resolve;

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) mod backend;
