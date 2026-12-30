//! Builds KTX2 files from their header fields, since there's no encoder to make them with.

/// A KTX2 file's header fields and descriptor.
#[derive(Clone, Copy)]
pub(crate) struct File<'a> {
    pub format: u32,
    pub size: [u32; 3],
    pub layers: u32,
    pub faces: u32,
    pub levels: u32,
    pub scheme: u32,
    pub color_model: u8,
    pub transfer: u8,
    pub is_premultiplied: bool,
    pub labels: &'a [u8],
    pub key_values: &'a [(&'a str, &'a str)],
    /// How many bytes a pixel is, which the format has to agree with. Basis files ignore it.
    pub pixel_bytes: u32,
    /// A mip level to give a byte too few.
    pub short_level: Option<u32>,
}

/// An 8×4 RGBA8 image with one level.
pub(crate) const RGBA8: File<'_> = File {
    format: 37,
    size: [8, 4, 0],
    layers: 0,
    faces: 1,
    levels: 1,
    scheme: 0,
    color_model: 1,
    transfer: 1,
    is_premultiplied: false,
    labels: &[0, 1, 2, 15],
    key_values: &[],
    pixel_bytes: 4,
    short_level: None,
};

/// An ETC1S image with no alpha.
pub(crate) const ETC1S: File<'_> = File { format: 0, scheme: 1, color_model: 163, labels: &[0], ..RGBA8 };

impl File<'_> {
    /// Returns how many bytes a level has once it's unpacked. ETC1S files say 0.
    fn level_bytes(&self, level: u32) -> u64 {
        let [width, height, depth] = self.size.map(|side| u64::from((side >> level).max(1)));
        let images = depth * u64::from(self.layers.max(1)) * u64::from(self.faces);
        let bytes = match self.color_model {
            163 => return 0,
            166 | 167 => width.div_ceil(4) * height.div_ceil(4) * 16 * images,
            _ => width * height * u64::from(self.pixel_bytes) * images,
        };
        bytes - u64::from(self.short_level == Some(level))
    }

    /// Returns the file's bytes. The levels share their data, which is all zeros.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        // Packed levels can be any size, and the sizes that make no sense don't need their data.
        let stored = |level| if self.scheme == 0 { self.level_bytes(level).min(1 << 16) } else { 16 };
        let data = vec![0; usize::try_from(stored(0)).expect("it's capped") + 1];
        self.with_data(&data, |level| (0, stored(level)))
    }

    /// Returns the file's bytes with these levels, largest first, each packed as `scheme` says.
    pub(crate) fn with_levels(&self, levels: &[Vec<u8>]) -> Vec<u8> {
        let length = |level: &Vec<u8>| level.len() as u64;
        self.with_data(&levels.concat(), |level| {
            let level = level as usize;
            (levels[..level].iter().map(length).sum(), length(&levels[level]))
        })
    }

    /// Returns the file's bytes, ending in `data`, where `place` gives each level's offset and length.
    fn with_data(&self, data: &[u8], place: impl Fn(u32) -> (u64, u64)) -> Vec<u8> {
        let samples: Vec<u8> =
            self.labels.iter().flat_map(|&label| [[0, 0, 7, label].as_slice(), &[0; 12]].concat()).collect();
        let block = u32::try_from(24 + samples.len()).expect("the descriptor is small");
        let descriptor = [
            (block + 4).to_le_bytes().as_slice(),
            &[0; 4],
            &(2 | block << 16).to_le_bytes(),
            &[self.color_model, 1, self.transfer, u8::from(self.is_premultiplied)],
            &[0; 12],
            &samples,
        ]
        .concat();

        let mut key_values = Vec::new();
        for (key, value) in self.key_values {
            let length = u32::try_from(key.len() + value.len() + 2).expect("the entry is small");
            key_values.extend(length.to_le_bytes());
            key_values.extend(format!("{key}\0{value}\0").bytes());
            key_values.resize(key_values.len().next_multiple_of(4), 0);
        }

        let levels = self.levels.max(1);
        let descriptor_start = 80 + 24 * levels;
        let key_values_start = descriptor_start + block + 4;
        let key_values_length = u32::try_from(key_values.len()).expect("the entries are small");
        let data_start = key_values_start + key_values_length;

        let [width, height, depth] = self.size;
        let mut file = b"\xABKTX 20\xBB\r\n\x1A\n".to_vec();
        for field in [self.format, 1, width, height, depth, self.layers, self.faces, self.levels, self.scheme] {
            file.extend(field.to_le_bytes());
        }
        for field in [descriptor_start, block + 4, key_values_start, key_values_length] {
            file.extend(field.to_le_bytes());
        }
        // No supercompression global data.
        file.extend([0; 16]);
        for level in 0..levels {
            let (offset, length) = place(level);
            for field in [u64::from(data_start) + offset, length, self.level_bytes(level)] {
                file.extend(field.to_le_bytes());
            }
        }
        [file, descriptor, key_values, data.to_vec()].concat()
    }
}

/// Returns a Zstandard frame of `blocks` blocks, each 128 KiB of the same byte.
pub(crate) fn endless(header: &[u8], blocks: usize) -> Vec<u8> {
    // Its size, and its type, a run of one byte. It isn't the last block.
    let [low, middle, high, _] = ((128_u32 * 1024) << 3 | 1 << 1).to_le_bytes();
    let blocks = [low, middle, high, 7].repeat(blocks);
    [&[0x28, 0xB5, 0x2F, 0xFD], header, &blocks].concat()
}
