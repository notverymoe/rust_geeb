//! Finds where a decoded row's pixels go in the texture.
//!
//! There are three kinds of position, and each step goes from one to the next:
//!
//! 1. **Stored:** a pixel in the file, by column and row.
//! 2. **Upright:** the same pixel once the image is turned the right way up, which [`Walk`] gives.
//! 3. **Texture:** its byte in the texture, which holds one layer after another, tightly packed.
//!
//! A row that crosses several tiles goes to a different layer in each, so it's split into a [`Run`] for each tile.
//! Within a run, pixels are evenly spaced whatever the image looks like: turning it changes the direction, and
//! interlacing multiplies the distance.

use std::{iter, ops::Range};

use crate::probe::Orientation;

/// Which of an image's pixels a decoded row starts at, and how far apart they are.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    /// The row they're all in, as stored.
    pub row: usize,

    /// The column of the first one, as stored.
    pub first_column: usize,

    /// How many columns there are from one to the next. It's 1 unless the image is interlaced.
    pub spacing: usize,
}

/// The part of a line that goes into one tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    /// Which of the line's pixels.
    pub pixels: Range<usize>,

    /// The byte the first one goes to.
    pub start: usize,

    /// How many bytes there are from one to the next. It's negative if they run backwards.
    pub step: isize,
}

/// Where an image's pixels go in the texture.
#[derive(Debug, Clone)]
pub(crate) struct Placement {
    walk: Walk,
    tile_width: usize,
    tile_height: usize,

    /// How many tiles there are across the upright image.
    columns: usize,

    /// How many tiles the texture takes. Any after them are skipped.
    layers: usize,

    /// How many bytes a pixel of the texture is.
    pixel_bytes: usize,

    /// How many of the stored rows have to be read to fill the texture.
    rows: usize,
}

impl Placement {
    /// Returns the placement of an image stored as `stored` pixels, which `orientation` turns upright.
    ///
    /// Each of the texture's `layers` takes a tile of `tile` pixels from the upright image, left to right and then
    /// top to bottom. The tile is the whole image where it isn't cut up.
    pub(crate) fn new(
        orientation: Orientation,
        stored: [u32; 2],
        tile: [u32; 2],
        layers: u32,
        pixel_bytes: u32,
    ) -> Self {
        let [stored_width, stored_height] = stored.map(|side| side as usize);
        let [tile_width, tile_height] = tile.map(|side| side as usize);
        let walk = Walk::new(orientation, stored_width, stored_height);
        let upright_width = if walk.next_column.x == 0 { stored_height } else { stored_width };
        let columns = upright_width / tile_width;
        let layers = layers as usize;

        // Tiles are taken from the upright image's top left, so rows can only be left out at the end where they run away
        // from there.
        let rows = match walk.next_row {
            Point { y: 1, .. } => layers.div_ceil(columns) * tile_height,
            Point { x: 1, .. } => layers.min(columns) * tile_width,
            Point { .. } => stored_height,
        };
        Self { walk, tile_width, tile_height, columns, layers, pixel_bytes: pixel_bytes as usize, rows }
    }

    /// Returns how many of the stored rows have to be read. Any after them only hold tiles that aren't taken.
    pub(crate) const fn rows(&self) -> usize {
        self.rows
    }

    /// Returns the runs of a line of `count` pixels, one for each tile it crosses, without those in skipped tiles.
    pub(crate) fn runs(&self, line: Line, count: usize) -> impl Iterator<Item = Run> {
        let mut done = 0;
        iter::from_fn(move || {
            while done < count {
                let (length, run) = self.run_at(line, count, done);
                done += length;
                if run.is_some() {
                    return run;
                }
            }
            None
        })
    }

    /// Returns how many pixels after the first `done` are in the same tile, and their run unless it's skipped.
    fn run_at(&self, line: Line, count: usize, done: usize) -> (usize, Option<Run>) {
        // Where the next pixel is in the upright image.
        let position = self.walk.position(line.first_column + done * line.spacing, line.row);
        let (x, y) = (position.x as usize, position.y as usize);

        // Which tile that is, and where in the tile.
        let layer = (y / self.tile_height) * self.columns + x / self.tile_width;
        let (tile_x, tile_y) = (x % self.tile_width, y % self.tile_height);

        // How many positions are left in the tile, going the way the line goes.
        let room = match self.walk.next_column {
            Point { x: 1, .. } => self.tile_width - 1 - tile_x,
            Point { x: -1, .. } => tile_x,
            Point { y: 1, .. } => self.tile_height - 1 - tile_y,
            Point { .. } => tile_y,
        };
        // The pixel it's on, and as many more as fit.
        let length = (1 + room / line.spacing).min(count - done);

        let run = (layer < self.layers).then(|| Run {
            pixels: done..done + length,
            start: self.byte_of(layer, tile_x, tile_y),
            step: self.bytes_moved(self.walk.next_column) * line.spacing as isize,
        });
        (length, run)
    }

    /// Returns the byte that a pixel of a layer starts at.
    const fn byte_of(&self, layer: usize, tile_x: usize, tile_y: usize) -> usize {
        let rows_before = layer * self.tile_height + tile_y;
        (rows_before * self.tile_width + tile_x) * self.pixel_bytes
    }

    /// Returns how many bytes it is to move one pixel this way inside a tile.
    const fn bytes_moved(&self, direction: Point) -> isize {
        (direction.x + direction.y * self.tile_width as isize) * self.pixel_bytes as isize
    }
}

/// A position in the upright image, or a direction to move in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    x: isize,
    y: isize,
}

const RIGHT: Point = Point { x: 1, y: 0 };
const LEFT: Point = Point { x: -1, y: 0 };
const DOWN: Point = Point { x: 0, y: 1 };
const UP: Point = Point { x: 0, y: -1 };

/// How to walk over the upright image in the order the file stores it.
#[derive(Debug, Clone, Copy)]
struct Walk {
    /// Where the first stored pixel is.
    start: Point,

    /// Which way the next stored column is.
    next_column: Point,

    /// Which way the next stored row is.
    next_row: Point,
}

impl Walk {
    /// Returns the walk for an image stored at this size.
    const fn new(orientation: Orientation, stored_width: usize, stored_height: usize) -> Self {
        // The last position along each stored side.
        let width = stored_width as isize - 1;
        let height = stored_height as isize - 1;

        let (x, y, next_column, next_row) = match orientation {
            Orientation::Upright => (0, 0, RIGHT, DOWN),
            Orientation::FlipX => (width, 0, LEFT, DOWN),
            Orientation::Rotate180 => (width, height, LEFT, UP),
            Orientation::FlipY => (0, height, RIGHT, UP),
            // From here on, a stored row becomes a column, so the sides swap over.
            Orientation::Transpose => (0, 0, DOWN, RIGHT),
            Orientation::Rotate90 => (height, 0, DOWN, LEFT),
            Orientation::Transverse => (height, width, UP, LEFT),
            Orientation::Rotate270 => (0, width, UP, RIGHT),
        };
        Self { start: Point { x, y }, next_column, next_row }
    }

    /// Returns where a stored pixel is in the upright image.
    const fn position(&self, column: usize, row: usize) -> Point {
        let (column, row) = (column as isize, row as isize);
        Point {
            x: self.start.x + column * self.next_column.x + row * self.next_row.x,
            y: self.start.y + column * self.next_column.y + row * self.next_row.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        decode::util::PixelWriter,
        load::{Format, TexMapRg},
        probe::{ChannelOrder, Channels},
    };

    const ORIENTATIONS: [Orientation; 8] = [
        Orientation::Upright,
        Orientation::FlipX,
        Orientation::Rotate180,
        Orientation::FlipY,
        Orientation::Transpose,
        Orientation::Rotate90,
        Orientation::Transverse,
        Orientation::Rotate270,
    ];

    /// The first column, column spacing, first row and row spacing of each of an interlaced PNG's passes.
    const PASSES: [[usize; 4]; 7] =
        [[0, 8, 0, 8], [4, 8, 0, 8], [0, 4, 4, 8], [2, 4, 0, 4], [0, 2, 2, 4], [1, 2, 0, 2], [0, 1, 1, 2]];

    /// Returns every line of an image and how many pixels it has, in the order a decoder gives them.
    fn lines(width: usize, height: usize, is_interlaced: bool) -> Vec<(Line, usize)> {
        let passes = if is_interlaced { PASSES.as_slice() } else { &[[0, 1, 0, 1]] };
        let mut lines = Vec::new();
        for &[first_column, spacing, first_row, row_spacing] in passes {
            if first_column < width {
                let count = (width - first_column).div_ceil(spacing);
                let rows = (first_row..height).step_by(row_spacing);
                lines.extend(rows.map(|row| (Line { row, first_column, spacing }, count)));
            }
        }
        lines
    }

    /// Checks a sheet of `grid` tiles by writing each pixel's own column and row, then looking at what's where.
    fn check(orientation: Orientation, tile: [u32; 2], grid: [u32; 2], layers: u32, is_interlaced: bool) {
        let format = Format::Rg8Unorm(TexMapRg::RG);
        let writer = PixelWriter::new(format, 0, Channels::Rg, ChannelOrder::Rgb);

        let upright = [tile[0] * grid[0], tile[1] * grid[1]];
        let swaps_sides = Walk::new(orientation, 2, 2).next_column.x == 0;
        let stored = if swaps_sides { [upright[1], upright[0]] } else { upright };
        let placement = Placement::new(orientation, stored, tile, layers, format.pixel_bytes());

        let [width, height] = stored.map(|side| side as usize);
        let [tile_width, tile_height] = tile.map(|side| side as usize);
        let mut texture = vec![0; layers as usize * tile_width * tile_height * 2];
        let mut pixels_written = 0;
        let mut rows_used = 0;
        for (line, count) in lines(width, height, is_interlaced) {
            let columns = (0..count).map(|index| line.first_column + index * line.spacing);
            let pixels: Vec<u8> = columns.flat_map(|column| [column as u8, line.row as u8]).collect();
            let used = placement.runs(line, count).map(|run| run.pixels.len()).sum::<usize>();
            pixels_written += used;
            if used > 0 {
                rows_used = rows_used.max(line.row + 1);
            }
            writer.write_line(&mut texture, &placement, line, &pixels);
        }

        // As many pixels are written as there are, and all of them are right, so none was written twice.
        assert_eq!(pixels_written * 2, texture.len());
        assert_eq!(placement.rows(), rows_used, "{orientation:?} {tile:?} {grid:?} {layers}");
        for row in 0..height {
            for column in 0..width {
                let Point { x, y } = placement.walk.position(column, row);
                let (x, y) = (x as usize, y as usize);
                let layer = y / tile_height * grid[0] as usize + x / tile_width;
                if layer < layers as usize {
                    let at = ((layer * tile_height + y % tile_height) * tile_width + x % tile_width) * 2;
                    assert_eq!(texture[at..at + 2], [column as u8, row as u8], "{orientation:?} {tile:?} {grid:?}");
                }
            }
        }
    }

    #[test]
    fn every_pixel_is_written_once_and_in_its_place() {
        for orientation in ORIENTATIONS {
            for (tile_width, tile_height) in (1..6).flat_map(|width| (1..6).map(move |height| (width, height))) {
                for (columns, rows) in (1..4).flat_map(|columns| (1..4).map(move |rows| (columns, rows))) {
                    // With and without a tile at the end that isn't taken.
                    // And with only the first row of them, and only the first.
                    for layers in [columns * rows, (columns * rows - 1).max(1), columns, 1] {
                        for is_interlaced in [false, true] {
                            check(orientation, [tile_width, tile_height], [columns, rows], layers, is_interlaced);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn each_orientation_moves_the_corners_where_exif_says() {
        // A 3 by 2 image. Its first pixel, the end of its first row, and the start of its last.
        for (orientation, first, end_of_row, last_row) in [
            (Orientation::Upright, (0, 0), (2, 0), (0, 1)),
            (Orientation::FlipX, (2, 0), (0, 0), (2, 1)),
            (Orientation::Rotate180, (2, 1), (0, 1), (2, 0)),
            (Orientation::FlipY, (0, 1), (2, 1), (0, 0)),
            (Orientation::Transpose, (0, 0), (0, 2), (1, 0)),
            (Orientation::Rotate90, (1, 0), (1, 2), (0, 0)),
            (Orientation::Transverse, (1, 2), (1, 0), (0, 2)),
            (Orientation::Rotate270, (0, 2), (0, 0), (1, 2)),
        ] {
            let walk = Walk::new(orientation, 3, 2);
            let position = |column, row| {
                let Point { x, y } = walk.position(column, row);
                (x, y)
            };
            let found = (position(0, 0), position(2, 0), position(0, 1));
            assert_eq!(found, (first, end_of_row, last_row), "{orientation:?}");
        }
    }

    #[test]
    fn a_row_is_one_run_unless_it_crosses_tiles() {
        let line = Line { row: 5, first_column: 0, spacing: 1 };
        let runs = |tile, layers| -> Vec<_> {
            Placement::new(Orientation::Upright, [8, 8], tile, layers, 4).runs(line, 8).collect()
        };
        // A whole image, and a vertical strip of two.
        assert_eq!(runs([8, 8], 1), [Run { pixels: 0..8, start: 5 * 8 * 4, step: 4 }]);
        assert_eq!(runs([8, 4], 2), runs([8, 8], 1));
        // A 2 by 2 grid, where the row is the second one of the bottom two tiles.
        let split =
            [Run { pixels: 0..4, start: (32 + 4) * 4, step: 4 }, Run { pixels: 4..8, start: (48 + 4) * 4, step: 4 }];
        assert_eq!(runs([4, 4], 4), split);

        // A line that stops inside a tile.
        let placement = Placement::new(Orientation::Upright, [8, 8], [4, 4], 4, 4);
        assert_eq!(placement.runs(line, 6).map(|run| run.pixels).collect::<Vec<_>>(), [0..4, 4..6]);
    }
}
