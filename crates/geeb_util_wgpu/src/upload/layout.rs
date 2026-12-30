//! Where a texture's mip levels are in its data, and which part to write
//! next. Pure, so it's tested without a device.

use std::ops::Range;

use super::TextureUploadError;

/// Where each mip level is in the data, largest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    levels: Vec<Level>,
}

/// One mip level's place in the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Level {
    /// Where it starts.
    start: usize,

    /// Bytes in a row of blocks. An uncompressed format's blocks are pixels.
    row_bytes: u32,

    /// Rows of blocks in a layer or slice.
    rows: u32,

    /// Layers, or slices, which halve with each level.
    images: u32,

    /// The width in pixels, rounded up to whole blocks, as every write needs
    /// it.
    width: u32,

    /// The height of a block in pixels.
    block_height: u32,
}

impl Level {
    /// Returns how many bytes it takes.
    fn bytes(&self) -> u64 {
        u64::from(self.row_bytes) * u64::from(self.rows) * u64::from(self.images)
    }
}

/// Part of a level to write: some rows of one layer, or whole layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Write {
    /// The mip level.
    pub(crate) level: u32,

    /// Where it goes in the level, in pixels and layers.
    pub(crate) origin: wgpu::Origin3d,

    /// How large it is, in pixels and layers.
    pub(crate) size: wgpu::Extent3d,

    /// Where it is in the data.
    pub(crate) bytes: Range<usize>,

    /// Bytes in a row of blocks.
    pub(crate) row_bytes: u32,

    /// Rows of blocks in a layer.
    pub(crate) rows_per_image: u32,

    /// The height of a block in pixels.
    block_height: u32,
}

impl Layout {
    /// Lays out every level of the texture `descriptor` describes, and returns
    /// them with how many bytes they take.
    fn all(descriptor: &wgpu::TextureDescriptor<'_>) -> Result<(Vec<Level>, u64), TextureUploadError> {
        let format = descriptor.format;
        let block_bytes = format.block_copy_size(None).ok_or(TextureUploadError::Format(format))?;
        let (block_width, block_height) = format.block_dimensions();

        let mut levels = Vec::new();
        // In `u64`, since a texture can be larger than web's addresses.
        let mut end = 0_u64;
        for size in (0..descriptor.mip_level_count).map_while(|level| descriptor.mip_level_size(level)) {
            // The smallest are less than a block, and stored as a whole one.
            let size = size.physical_size(format);
            let level = Level {
                start: end as usize,
                row_bytes: size.width / block_width * block_bytes,
                rows: size.height / block_height,
                images: size.depth_or_array_layers,
                width: size.width,
                block_height,
            };
            levels.push(level);
            end += level.bytes();
        }
        Ok((levels, end))
    }

    /// Lays out the texture `descriptor` describes, for `length` bytes of
    /// data, which say how many of its levels there are.
    ///
    /// # Errors
    ///
    /// As [`TextureUpload::new`](super::TextureUpload::new).
    pub(crate) fn new(descriptor: &wgpu::TextureDescriptor<'_>, length: usize) -> Result<Self, TextureUploadError> {
        let (mut levels, all_levels) = Self::all(descriptor)?;
        let first_level = levels.first().map_or(0, Level::bytes);
        // Those that are kept fit in the data, so their starts are in range.
        let mut end = 0;
        levels.retain(|level| {
            let is_held = end < length as u64;
            end += level.bytes();
            is_held
        });

        let held: u64 = levels.iter().map(Level::bytes).sum();
        if levels.is_empty() || held != length as u64 {
            return Err(TextureUploadError::DataLength {
                found: length,
                first_level,
                levels: descriptor.mip_level_count,
                all_levels,
            });
        }
        Ok(Self { levels })
    }

    /// Lays out the texture `descriptor` describes, whose smallest levels take
    /// `length` bytes, and returns where they start with it.
    ///
    /// # Errors
    ///
    /// As [`TextureUpload::with_later_levels`](super::TextureUpload::with_later_levels).
    pub(crate) fn ending_with(
        descriptor: &wgpu::TextureDescriptor<'_>,
        length: usize,
    ) -> Result<(Self, usize), TextureUploadError> {
        let (levels, all_levels) = Self::all(descriptor)?;
        let mut left = all_levels;
        let is_start = |level: &Level| {
            let is_start = left == length as u64;
            left -= level.bytes();
            is_start
        };
        let found = levels.iter().position(is_start);
        // Every level is in memory at some point, though not at once.
        let start = found.filter(|_| usize::try_from(all_levels).is_ok()).map(|first| levels[first].start);
        let start =
            start.ok_or(TextureUploadError::BaseLength { found: length, levels: descriptor.mip_level_count })?;
        Ok((Self { levels }, start))
    }

    /// Returns where the level that ends at `end` bytes into the data starts,
    /// or `None` if there's none before it.
    pub(crate) fn level_before(&self, end: usize) -> Option<usize> {
        self.levels.iter().rfind(|level| level.start < end).map(|level| level.start)
    }

    /// Returns the levels that are all there once only the first `left` bytes
    /// of the data aren't.
    pub(crate) fn ready_levels(&self, left: usize) -> Range<u32> {
        let end = self.levels.len() as u32;
        let first = self.levels.iter().position(|level| level.start >= left);
        first.map_or(end, |first| first as u32)..end
    }

    /// Returns how much of the first `left` bytes of the data is the level
    /// they end in, which has to go for that level to be there.
    pub(crate) fn bytes_to_next_level(&self, left: usize) -> usize {
        let level = self.levels.iter().rfind(|level| level.start < left);
        level.map_or(0, |level| left - level.start)
    }

    /// Returns the longer side in pixels of the level that the first `left`
    /// bytes of the data end in, or 0 if there are none left.
    pub(crate) fn next_level_side(&self, left: usize) -> u32 {
        let level = self.levels.iter().rfind(|level| level.start < left);
        level.map_or(0, |level| level.width.max(level.rows * level.block_height))
    }

    /// Returns the largest write that ends where the first `left` bytes of
    /// the data do, or `None` if there are none left: every whole layer of
    /// the level they end in, or the rest of a layer that's been started.
    pub(crate) fn next_write(&self, left: usize) -> Option<Write> {
        let index = self.levels.iter().rposition(|level| level.start < left)?;
        let level = &self.levels[index];
        // It's within the data, so a level's rows are far fewer than `u32`
        // counts, but for all of its layers' together.
        let rows_left = (left - level.start) / level.row_bytes as usize;
        let rows = level.rows as usize;
        let (images, started) = (rows_left / rows, (rows_left % rows) as u32);

        let (first_image, images, rows) =
            if started > 0 { (images as u32, 1, started) } else { (0, images as u32, level.rows) };
        let start = level.start + first_image as usize * level.rows as usize * level.row_bytes as usize;
        Some(Write {
            level: index as u32,
            origin: wgpu::Origin3d { x: 0, y: 0, z: first_image },
            size: wgpu::Extent3d {
                width: level.width,
                height: rows * level.block_height,
                depth_or_array_layers: images,
            },
            bytes: start..left,
            row_bytes: level.row_bytes,
            rows_per_image: level.rows,
            block_height: level.block_height,
        })
    }
}

impl Write {
    /// Returns the end of this write that `max_bytes` allows: as many whole
    /// layers as fit, or if none does, as many rows of the last. `None` if
    /// that isn't even a row, unless it's `forced` to take one.
    pub(crate) fn within(self, max_bytes: usize, forced: bool) -> Option<Self> {
        if self.bytes.len() <= max_bytes {
            return Some(self);
        }
        let row_bytes = self.row_bytes as usize;
        // Every layer here has the same rows, and only whole ones come
        // several at once.
        let image_rows = self.size.height / self.block_height;
        let image_bytes = image_rows as usize * row_bytes;
        let last_image = self.origin.z + self.size.depth_or_array_layers;

        let images = (max_bytes / image_bytes) as u32;
        if images > 0 {
            return Some(Self {
                origin: wgpu::Origin3d { z: last_image - images, ..self.origin },
                size: wgpu::Extent3d { depth_or_array_layers: images, ..self.size },
                bytes: self.bytes.end - images as usize * image_bytes..self.bytes.end,
                ..self
            });
        }

        let rows = ((max_bytes / row_bytes) as u32).max(u32::from(forced));
        (rows > 0).then(|| Self {
            origin: wgpu::Origin3d { x: 0, y: (image_rows - rows) * self.block_height, z: last_image - 1 },
            size: wgpu::Extent3d { height: rows * self.block_height, depth_or_array_layers: 1, ..self.size },
            bytes: self.bytes.end - rows as usize * row_bytes..self.bytes.end,
            ..self
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Returns a texture with every mip level it can have.
    pub(crate) fn texture(
        dimension: wgpu::TextureDimension,
        format: wgpu::TextureFormat,
        [width, height, layers]: [u32; 3],
    ) -> wgpu::TextureDescriptor<'static> {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: layers };
        wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: if dimension == wgpu::TextureDimension::D1 { 1 } else { size.max_mips(dimension) },
            sample_count: 1,
            dimension,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        }
    }

    /// Returns how many bytes all of the texture's levels take.
    fn all_bytes(descriptor: &wgpu::TextureDescriptor<'_>) -> usize {
        match Layout::new(descriptor, usize::MAX) {
            Err(TextureUploadError::DataLength { all_levels, .. }) => all_levels as usize,
            other => panic!("{other:?}"),
        }
    }

    /// Returns every call's writes, for this many bytes a call.
    fn calls(layout: &Layout, length: usize, max_bytes: usize) -> Vec<Vec<Write>> {
        let (mut left, mut calls) = (length, Vec::new());
        while left > 0 {
            let (before, mut writes) = (left, Vec::new());
            while let Some(write) = layout.next_write(left) {
                let Some(write) = write.within(max_bytes.saturating_sub(before - left), left == before) else { break };
                left = write.bytes.start;
                writes.push(write);
            }
            calls.push(writes);
        }
        calls
    }

    const D2: wgpu::TextureDimension = wgpu::TextureDimension::D2;
    const RGBA8: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
    const BC1: wgpu::TextureFormat = wgpu::TextureFormat::Bc1RgbaUnorm;

    #[test]
    fn every_byte_is_written_once_to_its_own_place() {
        for descriptor in [
            texture(D2, RGBA8, [16, 8, 1]),
            texture(D2, RGBA8, [5, 3, 4]),
            texture(D2, BC1, [16, 8, 6]),
            texture(wgpu::TextureDimension::D3, RGBA8, [8, 4, 6]),
            texture(wgpu::TextureDimension::D1, RGBA8, [7, 1, 1]),
        ] {
            let length = all_bytes(&descriptor);
            let layout = Layout::new(&descriptor, length).expect("it's every level");
            for max_bytes in [0, 1, 20, 64, 100, 1000, usize::MAX] {
                let writes: Vec<_> = calls(&layout, length, max_bytes).concat();
                let mut end = length;
                for write in &writes {
                    assert_eq!(write.bytes.end, end, "they follow one another, from the end");
                    end = write.bytes.start;

                    // Where its first byte belongs, from where it goes in the texture.
                    let level = &layout.levels[write.level as usize];
                    let row = write.origin.z * level.rows + write.origin.y / level.block_height;
                    assert_eq!(write.bytes.start, level.start + (row * level.row_bytes) as usize);
                    let rows = write.size.height / level.block_height * write.size.depth_or_array_layers;
                    assert_eq!(write.bytes.len(), (rows * level.row_bytes) as usize);

                    // Only whole layers go together, and nothing passes the edge.
                    assert!(write.origin.y / level.block_height + write.size.height / level.block_height <= level.rows);
                    assert!(write.origin.z + write.size.depth_or_array_layers <= level.images);
                    assert!(
                        write.size.depth_or_array_layers == 1 || write.size.height == level.rows * level.block_height
                    );
                }
                assert_eq!(end, 0, "{descriptor:?} at {max_bytes} bytes");
            }
        }
    }

    #[test]
    fn a_call_keeps_to_its_bytes_unless_a_row_is_more() {
        let descriptor = texture(D2, RGBA8, [64, 64, 3]);
        let length = all_bytes(&descriptor);
        let layout = Layout::new(&descriptor, length).expect("it's every level");
        let size = |writes: &Vec<Write>| writes.iter().map(|write| write.bytes.len()).sum::<usize>();
        for max_bytes in [256, 1000, 5000, 20_000] {
            let calls = calls(&layout, length, max_bytes);
            assert!(calls.iter().all(|writes| size(writes) <= max_bytes), "{max_bytes}");
            // Close to it as well, short by less than a row of the largest level.
            let all_but_last = &calls[..calls.len() - 1];
            assert!(all_but_last.iter().all(|writes| size(writes) + 256 > max_bytes), "{max_bytes}");
        }
        // A row of the largest is 256 bytes, so each call there is one row.
        assert!(calls(&layout, length, 10).iter().all(|writes| size(writes) <= 256));
    }

    #[test]
    fn with_no_limit_each_level_is_one_write() {
        let descriptor = texture(D2, RGBA8, [64, 64, 16]);
        let length = all_bytes(&descriptor);
        let layout = Layout::new(&descriptor, length).expect("it's every level");
        let calls = calls(&layout, length, usize::MAX);
        let levels: Vec<_> =
            calls.concat().iter().map(|write| (write.level, write.size.depth_or_array_layers)).collect();
        assert_eq!(calls.len(), 1);
        assert_eq!(levels, (0..7).rev().map(|level| (level, 16)).collect::<Vec<_>>());
    }

    #[test]
    fn levels_are_ready_from_the_smallest() {
        // 64, 16 and 4 bytes.
        let descriptor = texture(D2, RGBA8, [4, 4, 1]);
        let layout = Layout::new(&descriptor, 84).expect("it's every level");
        for (left, ready) in [(84, 3..3), (81, 3..3), (80, 2..3), (65, 2..3), (64, 1..3), (1, 1..3), (0, 0..3)] {
            assert_eq!(layout.ready_levels(left), ready, "{left} bytes left");
        }
    }

    #[test]
    fn the_next_levels_longer_side_is_in_pixels() {
        for size in [[8, 32, 1], [32, 8, 1]] {
            // Blocks of 16 bytes for each 4×4 pixels: 256, 64, 16 and then 16 for each of the last three.
            let descriptor = texture(D2, wgpu::TextureFormat::Bc7RgbaUnorm, size);
            let layout = Layout::new(&descriptor, 384).expect("it's every level");
            for (left, side) in [(0, 0), (1, 32), (256, 32), (257, 16), (320, 16), (321, 8), (384, 4)] {
                assert_eq!(layout.next_level_side(left), side, "{size:?} with {left} bytes left");
            }
        }
    }

    #[test]
    fn the_data_says_how_many_levels_it_has() {
        let descriptor = texture(D2, RGBA8, [4, 4, 1]);
        for (length, levels) in [(64, 1), (80, 2), (84, 3)] {
            let layout = Layout::new(&descriptor, length).expect("it's whole levels");
            assert_eq!(layout.ready_levels(0), 0..levels);
        }
        for found in [0, 1, 63, 65, 83, 85] {
            let expected = TextureUploadError::DataLength { found, first_level: 64, levels: 3, all_levels: 84 };
            assert_eq!(Layout::new(&descriptor, found), Err(expected));
        }
    }

    #[test]
    fn a_format_with_no_layout_in_memory_is_an_error() {
        let format = wgpu::TextureFormat::Depth24Plus;
        assert_eq!(Layout::new(&texture(D2, format, [4, 4, 1]), 64), Err(TextureUploadError::Format(format)));
    }
}
