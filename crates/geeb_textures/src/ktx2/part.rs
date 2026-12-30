//! Reads a file in parts: its start, which says where every mip level is, and then any of the levels.
//!
//! Neither `ktx2` nor `basisu` takes part of a file. So the levels that were read go into a small file of their own,
//! with the original's description of itself, as if it had never had any others. Everything that reads a whole file
//! then reads that one.

use std::ops::Range;

use ktx2::{Header, LevelIndex, Reader, SupercompressionScheme};

use crate::{
    error::ImageError,
    ktx2::{
        check::{check_block_sides, check_key_values},
        probe::{LevelSize, describe},
    },
    probe::ImageHeaderInfo,
};

/// The most mip levels a texture whose sides fit in 32 bits can have.
const MOST_LEVELS: u32 = 32;

/// Everything in a file but its mip levels. It's a few hundred bytes, or for ETC1S, whose levels share codebooks, about
/// 10 KiB, and 40 at its highest quality. A file is laid out with all of it first. One that isn't can still be read, but
/// this then holds the levels that come before the end of it too.
pub(crate) struct FileStart {
    bytes: Vec<u8>,
    header: Header,
    file_length: u64,
}

impl FileStart {
    /// How much of a file to read first, which is more than the start takes in all but high-quality ETC1S. Those are read
    /// again from the beginning.
    pub(crate) const FIRST_READ: u64 = 16 * 1024;

    /// Returns how many bytes the start takes, given at least as much of it as says so, or the whole file.
    ///
    /// # Errors
    ///
    /// Returns an error if it isn't a KTX2 file, or is cut short or damaged there.
    pub(crate) fn length(first: &[u8]) -> Result<u64, ImageError> {
        let header = read_header(first)?;
        let index = header.index;
        let sections = [
            (u64::from(index.dfd_byte_offset), u64::from(index.dfd_byte_length)),
            (u64::from(index.kvd_byte_offset), u64::from(index.kvd_byte_length)),
            (index.sgd_byte_offset, index.sgd_byte_length),
        ];
        let levels_end = (Header::LENGTH + level_count(&header) as usize * LevelIndex::LENGTH) as u64;
        let end =
            sections.iter().try_fold(levels_end, |end, (start, length)| Some(end.max(start.checked_add(*length)?)));
        end.ok_or_else(|| ImageError::malformed("one of its sections is past its end"))
    }

    /// Reads a file's start from its first bytes, which can go on past it.
    ///
    /// # Errors
    ///
    /// Returns an error if it isn't a KTX2 file, or `first` is shorter than [`length`](Self::length), or a level isn't
    /// inside the file.
    pub(crate) fn new(first: &[u8], file_length: u64) -> Result<Self, ImageError> {
        let length = Self::length(first)?;
        let bytes = usize::try_from(length).ok().and_then(|length| first.get(..length));
        let bytes = bytes.ok_or_else(|| ImageError::malformed("it ends before its mip levels"))?.to_vec();
        let start = Self { header: read_header(&bytes)?, bytes, file_length };
        for level in 0..start.levels() {
            let place = start.level(level);
            if place.byte_offset.checked_add(place.byte_length).is_none_or(|end| end > file_length) {
                return Err(ImageError::malformed(format!("its mip level {level} is past its end")));
            }
        }
        Ok(start)
    }

    /// Returns how many mip levels the file holds, which is at least one.
    pub(crate) fn levels(&self) -> u32 {
        level_count(&self.header)
    }

    /// Returns the whole file's length.
    pub(crate) const fn file_length(&self) -> u64 {
        self.file_length
    }

    /// Returns where these levels are in the file. Files hold their levels in order, so there's nothing else between
    /// them.
    pub(crate) fn place(&self, levels: Range<u32>) -> Range<u64> {
        let places = || levels.clone().map(|level| self.level(level));
        let start = places().map(|place| place.byte_offset).min().unwrap_or(0);
        let end = places().map(|place| place.byte_offset + place.byte_length).max().unwrap_or(0);
        start..end
    }

    /// Reads the header, as a probe of the whole file does.
    ///
    /// # Errors
    ///
    /// The probe's.
    pub(crate) fn probe(&self) -> Result<ImageHeaderInfo, ImageError> {
        // One level, which is empty and never read.
        let file = self.small_file(0..1, |_| Ok(&[]))?;
        check_block_sides(&file)?;
        check_key_values(&file)?;
        let reader = Reader::new(&file[..]).map_err(|error| ImageError::malformed(error.to_string()))?;
        let levels = (0..self.levels()).map(|level| {
            let place = self.level(level);
            // How far back a frame refers isn't known before it's read, so it counts as the most it can.
            LevelSize { stored: place.byte_length, unpacked: place.uncompressed_byte_length, frame: &[] }
        });
        describe(&reader, self.header, levels)
    }

    /// Returns a file that holds only `levels`, given the `bytes` of the file at their [`place`](Self::place).
    ///
    /// # Errors
    ///
    /// Returns an error if `bytes` is short, or ETC1S's global data doesn't describe every image.
    pub(crate) fn file_of(&self, levels: Range<u32>, bytes: &[u8]) -> Result<Vec<u8>, ImageError> {
        let start = self.place(levels.clone()).start;
        self.small_file(levels, |place| {
            let from = usize::try_from(place.byte_offset - start).ok();
            let level = from.and_then(|from| bytes.get(from..)?.get(..usize::try_from(place.byte_length).ok()?));
            level.ok_or_else(|| ImageError::malformed("it's cut short"))
        })
    }

    /// Returns a file of `levels`, whose bytes `level_bytes` gives.
    fn small_file<'a>(
        &self,
        levels: Range<u32>,
        level_bytes: impl Fn(LevelIndex) -> Result<&'a [u8], ImageError>,
    ) -> Result<Vec<u8>, ImageError> {
        let index = self.header.index;
        let section = |offset: u64, length: u64| &self.bytes[offset as usize..][..length as usize];
        let descriptor = section(index.dfd_byte_offset.into(), index.dfd_byte_length.into());
        let key_values = section(index.kvd_byte_offset.into(), index.kvd_byte_length.into());
        let global = section(index.sgd_byte_offset, index.sgd_byte_length);
        let global = if self.header.supercompression_scheme == Some(SupercompressionScheme::BasisLZ) {
            self.global_data_of(global, levels.clone())?
        } else {
            global.to_vec()
        };

        // The header, whose places are filled in as they're known, and the level index.
        let mut file = self.bytes[..Header::LENGTH].to_vec();
        let halve = |side: u32| if side == 0 { 0 } else { (side >> levels.start).max(1) };
        set(&mut file, 20, &halve(self.header.pixel_width).to_le_bytes());
        set(&mut file, 24, &halve(self.header.pixel_height).to_le_bytes());
        set(&mut file, 40, &(levels.len() as u32).to_le_bytes());
        file.resize(Header::LENGTH + levels.len() * LevelIndex::LENGTH, 0);

        for (at, section) in [(48, descriptor), (56, key_values)] {
            let start = file.len() as u32;
            set(&mut file, at, &[start.to_le_bytes(), (section.len() as u32).to_le_bytes()].concat());
            file.extend_from_slice(section);
        }
        file.resize(file.len().next_multiple_of(8), 0);
        let start = file.len() as u64;
        set(&mut file, 64, &[start.to_le_bytes(), (global.len() as u64).to_le_bytes()].concat());
        file.extend_from_slice(&global);

        // Smallest first, as in any file. Blocks start at a multiple of their size.
        for (place, level) in levels.enumerate().rev() {
            let level = self.level(level);
            let bytes = level_bytes(level)?;
            file.resize(file.len().next_multiple_of(16), 0);
            let entry = LevelIndex { byte_offset: file.len() as u64, byte_length: bytes.len() as u64, ..level };
            set(&mut file, Header::LENGTH + place * LevelIndex::LENGTH, &entry.as_bytes());
            file.extend_from_slice(bytes);
        }
        // `ktx2` wants something after the sections, even with nothing in the level.
        file.push(0);
        Ok(file)
    }

    /// Returns ETC1S's global data for `levels` alone.
    ///
    /// It starts with a header and a description of every image, level by level. The rest is the codebooks, which all of
    /// the levels share.
    fn global_data_of(&self, global: &[u8], levels: Range<u32>) -> Result<Vec<u8>, ImageError> {
        const HEADER: usize = 20;
        const DESCRIPTION: usize = 20;

        let images = [self.header.layer_count, self.header.pixel_depth, self.header.face_count]
            .into_iter()
            .try_fold(DESCRIPTION, |bytes, count| bytes.checked_mul(count.max(1) as usize));
        let split = images.and_then(|level_bytes| {
            let (header, rest) = global.split_at_checked(HEADER)?;
            let (descriptions, codebooks) = rest.split_at_checked(level_bytes.checked_mul(self.levels() as usize)?)?;
            let range = levels.start as usize * level_bytes..levels.end as usize * level_bytes;
            Some([header, &descriptions[range], codebooks].concat())
        });
        split.ok_or_else(|| ImageError::malformed("its global data doesn't describe all of its images"))
    }

    /// Returns what the index says of a level.
    fn level(&self, level: u32) -> LevelIndex {
        let entry = &self.bytes[Header::LENGTH + level as usize * LevelIndex::LENGTH..];
        LevelIndex::from_bytes(entry.first_chunk().expect("the start holds the whole index"))
    }
}

/// Reads the header at the start of a file.
fn read_header(first: &[u8]) -> Result<Header, ImageError> {
    let header = first.first_chunk().ok_or_else(|| ImageError::malformed("it's cut short in its header"))?;
    let header = Header::from_bytes(header).map_err(|error| ImageError::malformed(error.to_string()))?;
    if header.level_count > MOST_LEVELS {
        return Err(ImageError::malformed(format!("it has {} mip levels", header.level_count)));
    }
    Ok(header)
}

/// Returns how many levels a file with this header holds. A count of 0 asks for mips to be generated, and comes with
/// one level.
fn level_count(header: &Header) -> u32 {
    header.level_count.max(1)
}

/// Writes `value` over what's at `start`.
fn set(file: &mut [u8], start: usize, value: &[u8]) {
    file[start..start + value.len()].copy_from_slice(value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ktx2::{
        probe::probe,
        testing::{ETC1S, File, RGBA8},
    };

    /// Returns a test file's start.
    fn start(file: &[u8]) -> Result<FileStart, ImageError> {
        FileStart::new(file, file.len() as u64)
    }

    /// The Basis test files that load.
    const FILES: [&[u8]; 9] = [
        include_bytes!("../../test_data/basis/etc1s-alpha.ktx2"),
        include_bytes!("../../test_data/basis/etc1s-array.ktx2"),
        include_bytes!("../../test_data/basis/etc1s-cube.ktx2"),
        include_bytes!("../../test_data/basis/etc1s-cube-array.ktx2"),
        include_bytes!("../../test_data/basis/uastc-alpha.ktx2"),
        include_bytes!("../../test_data/basis/uastc-cube-array.ktx2"),
        include_bytes!("../../test_data/basis/uastc-hdr.ktx2"),
        include_bytes!("../../test_data/basis/uastc-tall.ktx2"),
        include_bytes!("../../test_data/basis/uastc-unpacked.ktx2"),
    ];

    #[test]
    fn a_files_start_probes_as_the_whole_file_does() {
        for file in FILES {
            let length = FileStart::length(file).expect("it's valid") as usize;
            assert!(length < file.len());
            let start = FileStart::new(&file[..length], file.len() as u64).expect("that's all of it");
            let (found, whole) = (start.probe().expect("it's valid"), probe(file).expect("it's valid"));
            assert_eq!((found.width, found.height, found.depth), (whole.width, whole.height, whole.depth));
            assert_eq!((found.channels, found.encoding), (whole.channels, whole.encoding));
            assert_eq!((found.mip_levels, found.supercompression), (whole.mip_levels, whole.supercompression));
            assert_eq!((found.transfer_function, found.orientation), (whole.transfer_function, whole.orientation));
            assert_eq!((found.is_premultiplied, found.is_animated), (whole.is_premultiplied, whole.is_animated));
            assert!(found.transient_bytes >= whole.transient_bytes);
        }
    }

    #[test]
    fn a_probe_of_the_start_finds_what_one_of_the_file_does() {
        let is_animated = |file: &[u8]| start(file).and_then(|start| start.probe()).map(|header| header.is_animated);
        assert!(is_animated(include_bytes!("../../test_data/basis/reject-video.ktx2")).is_ok_and(|animated| animated));
        // A level of the wrong size, too many levels, a cubemap that isn't square, and a volume of Basis.
        for file in [
            File { short_level: Some(1), levels: 2, ..RGBA8 },
            File { levels: 5, ..RGBA8 },
            File { faces: 6, ..RGBA8 },
            File { size: [8, 4, 2], ..ETC1S },
        ] {
            assert!(probe(&file.bytes()).is_err() && start(&file.bytes()).and_then(|start| start.probe()).is_err());
        }
    }

    #[test]
    fn a_small_file_is_the_size_of_its_largest_level() {
        for file in FILES {
            let (start, whole) = (start(file).expect("it's valid"), probe(file).expect("it's valid"));
            for level in 0..start.levels() {
                let place = start.place(level..start.levels());
                let bytes = &file[place.start as usize..place.end as usize];
                let small = start.file_of(level..start.levels(), bytes).expect("every level is there");
                if whole.encoding == crate::probe::Encoding::Basis(crate::probe::BasisKind::Etc1s) {
                    // Its global data is an image's description shorter for every image that's left out.
                    let sections =
                        |file: &[u8]| Reader::new(file).expect("it's valid").supercompression_global_data().len();
                    assert_eq!(sections(file) - sections(&small), (level * whole.depth * 20) as usize);
                }
                let index_end = 80 + 24 * (start.levels() - level);
                let descriptor = Reader::new(&small[..]).expect("it's valid").header().index.dfd_byte_offset;
                assert_eq!(descriptor, index_end, "there's no gap");
                let header = probe(&small).expect("it's a file of its own");
                let halve = |side: u32| (side >> level).max(1);
                assert_eq!((header.width, header.height), (halve(whole.width), halve(whole.height)));
                assert_eq!((header.depth, header.mip_levels), (whole.depth, whole.mip_levels - level));
                assert!(start.file_of(level..start.levels(), &bytes[..bytes.len() - 1]).is_err(), "it's cut short");
            }
        }
    }

    #[test]
    fn a_start_goes_as_far_as_its_last_section_and_its_index() {
        let mut file = File { levels: 3, ..RGBA8 }.bytes();
        let sections = Reader::new(&file[..]).expect("it's valid").header().index;
        let end = u64::from(sections.kvd_byte_offset + sections.kvd_byte_length);
        assert_eq!(FileStart::length(&file).expect("it's valid"), end);
        file[48..80].fill(0);
        assert_eq!(FileStart::length(&file).expect("the header is valid"), 80 + 3 * 24);

        for (levels, is_valid) in [(32_u32, true), (33, false)] {
            set(&mut file, 40, &levels.to_le_bytes());
            assert_eq!(FileStart::length(&file).is_ok(), is_valid, "{levels}");
        }
    }

    #[test]
    fn a_damaged_start_is_malformed() {
        let file = File { levels: 2, ..RGBA8 }.bytes();
        let broken = |at: usize, value: &[u8]| {
            let mut file = file.clone();
            set(&mut file, at, value);
            matches!(start(&file), Err(ImageError::Malformed(_)))
        };
        assert!(!broken(0, &file[..1]), "it's fine as it is");
        // Its number of levels, its sections' places and lengths, and its first level's.
        assert!(broken(40, &[0xFF; 4]) && broken(40, &33_u32.to_le_bytes()));
        for at in [48, 52, 56, 60] {
            assert!(broken(at, &[0xFF; 4]), "{at}");
        }
        for at in [64, 72, 80, 88] {
            assert!(broken(at, &[0xFF; 8]), "{at}");
        }
        for length in [0, 11, 79, 80, 100, FileStart::length(&file).expect("it's valid") as usize - 1] {
            assert!(FileStart::new(&file[..length], file.len() as u64).is_err(), "{length}");
        }
        assert!(FileStart::new(&file, file.len() as u64 / 2).is_err(), "the levels are past the end");
    }
}
