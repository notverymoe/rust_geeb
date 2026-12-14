//! The web backend's pure helpers: building fetch URLs and storage keys, and
//! carrying bytes through `localStorage`, which only holds strings.
//!
//! They're compiled for tests on every target too, so their tests run
//! natively.

use crate::path::{Component, Path};

/// Percent-encodes `component` as JavaScript's `encodeURIComponent` does, so
/// characters such as `#`, `?` and spaces stay part of the file name rather
/// than starting a fragment or a query.
pub(crate) fn encode_component(component: &str) -> String {
    /// The characters `encodeURIComponent` leaves as they are.
    fn is_unreserved(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte)
    }

    /// The hex digits of a percent-encoded byte.
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(component.len());
    for byte in component.bytes() {
        if is_unreserved(byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0xF)]));
        }
    }
    encoded
}

/// Returns `dir` joined onto `base` with exactly one `/` between them, for a
/// remote base URL and the data directory under it.
pub(crate) fn join_url(base: &str, dir: &str) -> String {
    let (base, dir) = (base.trim_end_matches('/'), dir.trim_start_matches('/'));
    if base.is_empty() { dir.to_owned() } else { format!("{base}/{dir}") }
}

/// Returns the URL of `within`, a path inside `/data/`, under the data
/// directory's URL `data_url`, each component percent-encoded.
///
/// A relative `data_url` gives a relative URL, which `fetch` resolves against
/// the page's own address.
pub(crate) fn data_url(data_url: &str, within: &Path) -> String {
    let encoded: Vec<String> = within
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(encode_component(name)),
            Component::CurDir | Component::ParentDir => None,
        })
        .collect();
    join_url(data_url, &encoded.join("/"))
}

/// Returns the cart's storage prefix on web: the identity's non-empty parts,
/// joined with `.`, as `moe.notvery.blackout`, or `blackout` alone.
pub(crate) fn save_prefix(identity: &crate::FilesIdentity) -> String {
    let parts = [&identity.qualifier, &identity.organization, &identity.application];
    parts.into_iter().map(String::as_str).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(".")
}

/// Returns the `localStorage` key of the cart's NVRAM: the cart's prefix, so
/// carts sharing an origin keep apart.
pub(crate) fn nvram_key(prefix: &str) -> String {
    format!("{prefix}:nvram")
}

/// Returns `bytes` as a binary string, one character per byte, which is what
/// the browser's `btoa` encodes as base64.
pub(crate) fn bytes_to_binary(bytes: &[u8]) -> String {
    bytes.iter().copied().map(char::from).collect()
}

/// Returns the bytes of `binary`, a binary string as the browser's `atob`
/// decodes base64 into, or `None` if a character is beyond one byte, which
/// means it wasn't written by [`bytes_to_binary`].
pub(crate) fn binary_to_bytes(binary: &str) -> Option<Vec<u8>> {
    binary.chars().map(|c| u8::try_from(c).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreserved_characters_pass_through() {
        assert_eq!(encode_component("door_01-a.png"), "door_01-a.png");
        assert_eq!(encode_component("it's(1)!~*"), "it's(1)!~*");
    }

    #[test]
    fn reserved_and_non_ascii_characters_are_encoded() {
        assert_eq!(encode_component("a b#c?d%e"), "a%20b%23c%3Fd%25e");
        assert_eq!(encode_component("ü"), "%C3%BC");
    }

    #[test]
    fn urls_join_with_one_slash() {
        assert_eq!(join_url("https://cdn.example/game/", "/data/"), "https://cdn.example/game/data/");
        assert_eq!(join_url("data/", "textures/door.png"), "data/textures/door.png");
        assert_eq!(join_url("", "textures/door.png"), "textures/door.png");
    }

    #[test]
    fn a_data_url_encodes_each_component() {
        let within = Path::new("levels/a #1/map.txt");
        assert_eq!(data_url("data/", within), "data/levels/a%20%231/map.txt");
        assert_eq!(data_url("https://cdn.example/data", within), "https://cdn.example/data/levels/a%20%231/map.txt");
    }

    #[test]
    fn the_save_prefix_skips_empty_parts() {
        let identity = |q: &str, o: &str, a: &str| crate::FilesIdentity {
            qualifier: q.to_owned(),
            organization: o.to_owned(),
            application: a.to_owned(),
        };
        assert_eq!(save_prefix(&identity("moe", "notvery", "blackout")), "moe.notvery.blackout");
        assert_eq!(save_prefix(&identity("", "notvery", "blackout")), "notvery.blackout");
        assert_eq!(save_prefix(&identity("", "", "blackout")), "blackout");
    }

    #[test]
    fn the_nvram_key_carries_the_prefix() {
        assert_eq!(nvram_key("moe.notvery.blackout"), "moe.notvery.blackout:nvram");
    }

    #[test]
    fn every_byte_round_trips_through_a_binary_string() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(binary_to_bytes(&bytes_to_binary(&bytes)), Some(bytes));
    }

    #[test]
    fn a_character_beyond_a_byte_is_rejected() {
        assert_eq!(binary_to_bytes("ok\u{100}"), None);
    }
}
