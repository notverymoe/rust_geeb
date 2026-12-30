//! Checks for damage that `ktx2` doesn't look for, and panics or hangs on.

use crate::error::ImageError;

/// Checks that no descriptor gives a block a side of 256 pixels, which only a damaged file does.
///
/// Sides are stored less one, and `ktx2` panics as it adds it back to a byte of 255. Anything else that's wrong is left
/// for it to find.
pub(crate) fn check_block_sides(data: &[u8]) -> Result<(), ImageError> {
    /// What the descriptor that describes pixels starts with: its vendor and type, which are 0, and its version.
    const BASIC: [u8; 6] = [0, 0, 0, 0, 2, 0];

    let field = |start: usize| {
        let bytes = data.get(start..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes) as usize)
    };
    let (Some(start), Some(length)) = (field(48), field(52)) else { return Ok(()) };
    // The first 4 bytes are the length again.
    let mut descriptors = data.get(start..).and_then(|rest| rest.get(4..length)).unwrap_or_default();

    while let Some(&[_, _, _, _, _, _, low, high]) = descriptors.first_chunk() {
        let Some((descriptor, rest)) = descriptors.split_at_checked(u16::from_le_bytes([low, high]).into()) else {
            break;
        };
        if descriptor.is_empty() {
            break;
        }
        if descriptor.starts_with(&BASIC) && descriptor.get(12..16).is_some_and(|sides| sides.contains(&255)) {
            return Err(ImageError::malformed("its descriptor gives blocks a side of 256 pixels"));
        }
        descriptors = rest;
    }
    Ok(())
}

/// Checks that every key/value entry ends inside its section.
///
/// `ktx2` rounds an entry's end up to 4 bytes without checking, so on web, a length near 4 GiB wraps round to 0 and it
/// reads the same entry for ever.
pub(crate) fn check_key_values(data: &[u8]) -> Result<(), ImageError> {
    let field = |bytes: &[u8]| bytes.first_chunk().map(|bytes| u32::from_le_bytes(*bytes) as usize);
    let index = |start: usize| data.get(start..).and_then(field);
    let (Some(start), Some(length)) = (index(56), index(60)) else { return Ok(()) };
    let mut entries = data.get(start..).and_then(|rest| rest.get(..length)).unwrap_or_default();

    while let Some(length) = field(entries) {
        let rest = &entries[4..];
        if length > rest.len() {
            return Err(ImageError::malformed("its key/value data has an entry that goes past its end"));
        }
        // Entries are padded, though the last one may not be.
        entries = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
    }
    Ok(())
}
