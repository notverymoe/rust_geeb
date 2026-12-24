//! Builds KTX2 files from their header fields, since there's no encoder to make them with.

/// A KTX2 file's header fields and descriptor.
pub(crate) struct File<'a> {
    pub format: u32,
    pub size: [u32; 3],
    pub layers: u32,
    pub faces: u32,
    pub levels: u32,
    pub scheme: u32,
    pub color_model: u8,
    pub is_premultiplied: bool,
    pub labels: &'a [u8],
    pub key_values: &'a [(&'a str, &'a str)],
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
    is_premultiplied: false,
    labels: &[0, 1, 2, 15],
    key_values: &[],
};

/// An ETC1S image with no alpha.
pub(crate) const ETC1S: File<'_> = File { format: 0, scheme: 1, color_model: 163, labels: &[0], ..RGBA8 };

impl File<'_> {
    /// Returns the file's bytes, with 16 bytes of data that every level shares.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let samples: Vec<u8> =
            self.labels.iter().flat_map(|&label| [[0, 0, 7, label].as_slice(), &[0; 12]].concat()).collect();
        let block = u32::try_from(24 + samples.len()).expect("the descriptor is small");
        let descriptor = [
            (block + 4).to_le_bytes().as_slice(),
            &[0; 4],
            &(2 | block << 16).to_le_bytes(),
            &[self.color_model, 1, 1, u8::from(self.is_premultiplied)],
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
        for _ in 0..levels {
            for field in [u64::from(data_start), 16, 16] {
                file.extend(field.to_le_bytes());
            }
        }
        [file, descriptor, key_values, vec![0; 16]].concat()
    }
}
