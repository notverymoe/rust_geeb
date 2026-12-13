//! Naming captures: files written for the user rather than the cart, outside
//! the VFS, such as `geeb`'s screenshots.

/// The name to write the capture `name` under, without its extension: the
/// last component of `name`, so it can't leave the capture directory, with
/// any trailing `.extension` removed; or `capture`, if that leaves nothing
/// usable. `:` counts as a separator too, since Windows reads it as a drive
/// or a stream.
pub(crate) fn capture_stem(name: &str, extension: &str) -> String {
    let last = name.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let stem = last.strip_suffix(extension).and_then(|rest| rest.strip_suffix('.')).unwrap_or(last);
    if stem.is_empty() || stem == "." || stem == ".." { "capture".to_owned() } else { stem.to_owned() }
}

/// The file name of the `number`th capture under `stem`: `stem.extension`
/// for the first, then `stem-2.extension` and so on.
pub(crate) fn numbered_name(stem: &str, extension: &str, number: u32) -> String {
    if number == 1 { format!("{stem}.{extension}") } else { format!("{stem}-{number}.{extension}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_only_its_last_component_without_its_extension() {
        assert_eq!(capture_stem("3-door", "png"), "3-door");
        assert_eq!(capture_stem("3-door.png", "png"), "3-door");
        assert_eq!(capture_stem("../../etc/passwd", "png"), "passwd");
        assert_eq!(capture_stem("shots\\door.png", "png"), "door");
        assert_eq!(capture_stem("c:door", "png"), "door");
    }

    #[test]
    fn only_a_whole_extension_is_removed() {
        assert_eq!(capture_stem("doorpng", "png"), "doorpng");
        assert_eq!(capture_stem("door.png.png", "png"), "door.png");
    }

    #[test]
    fn an_empty_name_becomes_capture() {
        for name in ["", ".png", "dir/", "..", "."] {
            assert_eq!(capture_stem(name, "png"), "capture", "{name:?}");
        }
    }

    #[test]
    fn numbering_starts_with_the_bare_name_then_counts_from_2() {
        assert_eq!(numbered_name("door", "png", 1), "door.png");
        assert_eq!(numbered_name("door", "png", 2), "door-2.png");
        assert_eq!(numbered_name("door", "png", 10), "door-10.png");
    }
}
