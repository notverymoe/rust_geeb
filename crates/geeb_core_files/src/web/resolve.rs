//! Working out the web backend's URL and storage names at startup.

use crate::{
    FilesIdentity, FilesSettings,
    web::{
        DirBaseWeb, FilesWebSettings,
        encode::{join_url, save_prefix},
    },
};

/// Where the web backend's mounts are: the data directory's URL, and the
/// prefix of the cart's `localStorage` keys.
#[derive(Debug)]
pub(crate) struct ResolvedWeb {
    /// The URL `/data/` is fetched under. Relative URLs resolve against the
    /// page's own address.
    pub(crate) data_url: String,

    /// The cart's identity, so carts sharing an origin keep apart: the name
    /// of its directory in the origin's private file system, which holds
    /// `/save/`, and the prefix of its NVRAM's `localStorage` key.
    pub(crate) save_prefix: String,
}

impl ResolvedWeb {
    /// Resolves `settings` for the cart `identity` names. Nothing can fail:
    /// a URL that doesn't work shows as each read's error instead.
    pub(crate) fn from_settings(identity: &FilesIdentity, settings: &FilesSettings) -> Self {
        let FilesWebSettings { data_base, data_dir } = &settings.on_web;
        let data_url = match data_base {
            DirBaseWeb::Relative => data_dir.clone(),
            DirBaseWeb::Remote(base) => join_url(base, data_dir),
        };
        let save_prefix = save_prefix(identity);
        Self { data_url, save_prefix }
    }
}
