//! Reads the orientation from Exif metadata, which JPEG, PNG and WebP files can carry.
//!
//! Exif is laid out like a TIFF file: `II` or `MM` for the byte order, the number 42, and the offset of the first
//! directory. A directory is a count and then 12-byte entries, each a tag, a type, a count and either the value
//! or its offset. The orientation is tag `0x0112`, a 16-bit number from 1 to 8 stored in the entry itself.

use super::Orientation;

/// The orientation's tag.
const ORIENTATION: u16 = 0x0112;

/// The type of an entry holding 16-bit numbers.
const SHORT: u16 = 3;

/// Returns the orientation `exif` gives. It's upright if there is none, or the metadata is damaged, since the
/// image itself is still good.
pub(super) fn orientation(exif: &[u8]) -> Orientation {
    match find_orientation(exif) {
        Some(2) => Orientation::FlipX,
        Some(3) => Orientation::Rotate180,
        Some(4) => Orientation::FlipY,
        Some(5) => Orientation::Transpose,
        Some(6) => Orientation::Rotate90,
        Some(7) => Orientation::Transverse,
        Some(8) => Orientation::Rotate270,
        _ => Orientation::Upright,
    }
}

/// Returns the orientation's number, or `None` if there isn't one.
fn find_orientation(exif: &[u8]) -> Option<u16> {
    // JPEG's prefix, which some tools leave on in other formats.
    let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);

    let is_little_endian = match exif.get(..4)? {
        b"II\x2A\0" => true,
        b"MM\0\x2A" => false,
        _ => return None,
    };
    let read_u16 = |at: usize| {
        let bytes = exif.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if is_little_endian { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) })
    };
    let read_u32 = |at: usize| {
        let bytes = exif.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if is_little_endian { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) })
    };

    let directory = usize::try_from(read_u32(4)?).ok()?;
    let entries = directory.checked_add(2)?;
    (0..usize::from(read_u16(directory)?))
        .map_while(|index| entries.checked_add(index * 12))
        .find(|&entry| read_u16(entry) == Some(ORIENTATION))
        .filter(|&entry| read_u16(entry + 2) == Some(SHORT))
        .and_then(|entry| read_u16(entry + 8))
}

/// Returns Exif metadata holding only an orientation, for the tests of the formats that carry it.
#[cfg(test)]
pub(super) fn with_orientation(orientation: u8) -> Vec<u8> {
    let mut exif = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0]);
    exif
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_orientation_is_read() {
        let expected = [
            Orientation::Upright,
            Orientation::FlipX,
            Orientation::Rotate180,
            Orientation::FlipY,
            Orientation::Transpose,
            Orientation::Rotate90,
            Orientation::Transverse,
            Orientation::Rotate270,
        ];
        for (number, expected) in (1..).zip(expected) {
            assert_eq!(orientation(&with_orientation(number)), expected, "{number}");
        }
    }

    #[test]
    fn little_endian_metadata_with_jpegs_prefix_and_other_entries_is_read() {
        let mut exif = b"Exif\0\0II\x2A\0\x08\0\0\0\x02\0".to_vec();
        // The image's width, then the orientation.
        exif.extend(b"\0\x01\x03\0\x01\0\0\0\x40\0\0\0");
        exif.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0");
        assert_eq!(orientation(&exif), Orientation::Rotate90);
    }

    #[test]
    fn missing_or_damaged_metadata_is_upright() {
        let whole = with_orientation(6);
        // Up to the orientation's own bytes, which end at 20.
        for length in 0..20 {
            assert_eq!(orientation(&whole[..length]), Orientation::Upright, "{length} bytes");
        }
        assert_eq!(orientation(&with_orientation(9)), Orientation::Upright);
        // A directory far outside the data.
        assert_eq!(orientation(b"II\x2A\0\xFF\xFF\xFF\xFF"), Orientation::Upright);
    }
}
