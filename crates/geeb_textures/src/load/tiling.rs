use crate::error::ShapeProblem;

/// How an image is divided into a 2D array's layers, a 3D texture's slices or a 2D sheet's tiles.
///
/// Tiles are read left to right, then top to bottom, and always have to divide the image exactly: nothing is
/// scaled. An `aspect` is the ratio of a tile's width to its height, `[1, 1]` for square ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tiling {
    /// How to find them.
    cut: Cut,

    /// How many to take, or `None` for all of them.
    first: Option<u32>,
}

/// How an image is cut into tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// It isn't.
    None,

    /// Into this many tiles, in whichever grid fits. If it's relaxed, the last row can have blanks after them.
    Tiles { count: u32, aspect: [u32; 2], is_relaxed: bool },

    /// Into this many rows, of as many tiles as fit.
    Rows { rows: u32, aspect: [u32; 2] },

    /// Into this many columns, of as many tiles as fit.
    Columns { columns: u32, aspect: [u32; 2] },

    /// Into as many tiles of this size as fit.
    Size { tile: [u32; 2] },
}

/// What dividing an image gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Division {
    /// A tile's width and height, or the image's if it isn't cut into any.
    pub size: [u32; 2],

    /// How many tiles to take, or images if it isn't cut into any.
    pub layers: u64,

    /// The columns and rows of tiles, or `[1, 1]` if it isn't cut into any.
    pub grid: [u32; 2],
}

impl Tiling {
    /// No tiles: the layers are the images the file holds. KTX2 can hold several, and any other format has one.
    pub const NONE: Self = Self { cut: Cut::None, first: None };

    /// A sheet of exactly `count` tiles, in any grid and at any resolution.
    ///
    /// The count and the tiles' shape leave only one grid that fits. They can't tell a sheet from one with 4, 9 or
    /// 16 times as many tiles in the same shape, such as 6 by 16 for 3 by 8, where each layer then has several.
    ///
    /// # Panics
    ///
    /// If `count` or either side of `aspect` is 0.
    #[must_use]
    pub const fn tiles(count: u32, aspect: [u32; 2]) -> Self {
        assert!(count > 0, "a sheet needs at least one tile");
        Self::cut(Cut::Tiles { count, aspect: checked_aspect(aspect), is_relaxed: false })
    }

    /// A sheet of `rows` rows, as long as they like, at any resolution, such as one for each animation.
    ///
    /// [`TextureLoad::grid`](crate::TextureLoad::grid) says how many tiles a row turned out to have. Rows
    /// with fewer tiles end in blank layers.
    ///
    /// # Panics
    ///
    /// If `rows` or either side of `aspect` is 0.
    #[must_use]
    pub const fn rows(rows: u32, aspect: [u32; 2]) -> Self {
        assert!(rows > 0, "a sheet needs at least one row");
        Self::cut(Cut::Rows { rows, aspect: checked_aspect(aspect) })
    }

    /// A sheet of `columns` columns, as long as they like, at any resolution. One column is a vertical strip.
    ///
    /// # Panics
    ///
    /// If `columns` or either side of `aspect` is 0.
    #[must_use]
    pub const fn columns(columns: u32, aspect: [u32; 2]) -> Self {
        assert!(columns > 0, "a sheet needs at least one column");
        Self::cut(Cut::Columns { columns, aspect: checked_aspect(aspect) })
    }

    /// A sheet of tiles of `width` by `height` pixels, in any grid, however many there are.
    ///
    /// # Panics
    ///
    /// If either is 0.
    #[must_use]
    pub const fn tiles_of_size(width: u32, height: u32) -> Self {
        assert!(width > 0 && height > 0, "a tile needs a size");
        Self::cut(Cut::Size { tile: [width, height] })
    }

    /// Lets a sheet from [`tiles`](Self::tiles) have blanks after its last tile, as long as they're less than a
    /// row. The others take any number of tiles, so it changes nothing for them.
    ///
    /// There's still only one grid that fits, but it's more likely to fit a sheet that has the wrong number of
    /// tiles, such as 4 by 4 of 80 pixels read as 24 of 64.
    #[must_use]
    pub const fn relaxed(self) -> Self {
        match self.cut {
            Cut::Tiles { count, aspect, .. } => Self { cut: Cut::Tiles { count, aspect, is_relaxed: true }, ..self },
            Cut::None | Cut::Rows { .. } | Cut::Columns { .. } | Cut::Size { .. } => self,
        }
    }

    /// Takes only the first `count` layers, so any after them are ignored, and having fewer is an error. A 2D sheet
    /// stays whole, so for that it only checks that there are enough.
    ///
    /// # Panics
    ///
    /// If `count` is 0.
    #[must_use]
    pub const fn first(self, count: u32) -> Self {
        assert!(count > 0, "a texture needs at least one layer");
        Self { first: Some(count), ..self }
    }

    /// Returns every layer of an image cut like this.
    const fn cut(cut: Cut) -> Self {
        Self { cut, first: None }
    }

    /// Returns how a file holding `depth` images of this size divides into layers.
    pub(crate) fn divide(self, image: [u32; 2], depth: u32) -> Result<Division, ShapeProblem> {
        if self.cut != Cut::None && depth > 1 {
            return Err(ShapeProblem::AlreadyLayers);
        }
        let mut division = match self.cut {
            Cut::None => Division { size: image, layers: depth.into(), grid: [1, 1] },
            Cut::Tiles { count, aspect, is_relaxed } => {
                let tile = tile_for_count(image, count, aspect, is_relaxed).ok_or(ShapeProblem::NoGrid {
                    count,
                    aspect,
                    is_relaxed,
                })?;
                Division { layers: count.into(), ..Division::of_tiles(image, tile) }
            }
            Cut::Rows { rows, aspect } => {
                let tile =
                    side(image[1], rows).and_then(|height| Some([other_side(height, aspect[1], aspect[0])?, height]));
                let tile = tile.filter(|tile| fits(image, *tile)).ok_or(ShapeProblem::UnevenRows { rows, aspect })?;
                Division::of_tiles(image, tile)
            }
            Cut::Columns { columns, aspect } => {
                let tile =
                    side(image[0], columns).and_then(|width| Some([width, other_side(width, aspect[0], aspect[1])?]));
                let tile =
                    tile.filter(|tile| fits(image, *tile)).ok_or(ShapeProblem::UnevenColumns { columns, aspect })?;
                Division::of_tiles(image, tile)
            }
            Cut::Size { tile } if fits(image, tile) => Division::of_tiles(image, tile),
            Cut::Size { tile } => return Err(ShapeProblem::UnevenTiles { tile }),
        };

        if let Some(needed) = self.first {
            if division.layers < needed.into() {
                return Err(ShapeProblem::TooFewLayers { found: division.layers, needed });
            }
            division.layers = needed.into();
        }
        Ok(division)
    }
}

impl Division {
    /// Returns an image's division into tiles that fit it.
    fn of_tiles(image: [u32; 2], tile: [u32; 2]) -> Self {
        let [columns, rows] = [image[0] / tile[0], image[1] / tile[1]];
        Self { size: tile, layers: u64::from(columns) * u64::from(rows), grid: [columns, rows] }
    }
}

/// Returns `aspect`, having checked it.
const fn checked_aspect(aspect: [u32; 2]) -> [u32; 2] {
    assert!(aspect[0] > 0 && aspect[1] > 0, "an aspect ratio can't have a 0");
    aspect
}

/// Returns whether tiles of this size fill an image exactly.
const fn fits(image: [u32; 2], tile: [u32; 2]) -> bool {
    image[0].is_multiple_of(tile[0]) && image[1].is_multiple_of(tile[1])
}

/// Returns the side of a tile that fits `count` times into `length`, or `None` if it isn't whole pixels.
fn side(length: u32, count: u32) -> Option<u32> {
    length.is_multiple_of(count).then_some(length / count).filter(|side| *side > 0)
}

/// Returns a tile's other side from one side and their parts of the aspect ratio, or `None` if it isn't whole
/// pixels.
fn other_side(side: u32, ratio: u32, other_ratio: u32) -> Option<u32> {
    let scaled = u64::from(side) * u64::from(other_ratio);
    if !scaled.is_multiple_of(ratio.into()) {
        return None;
    }
    u32::try_from(scaled / u64::from(ratio)).ok().filter(|side| *side > 0)
}

/// Returns the size of the only tiles that `count` of fill an image, or `None` if no grid does.
///
/// The largest tiles of this shape that fill the image give the smallest grid. Every other grid splits each of
/// those into 2 by 2, 3 by 3 and so on, so it has 4, 9 and so on times as many tiles, and no two grids have the same
/// count. When it's relaxed, the grid can have up to a row less one of blanks, and still only one fits: the next size
/// up always adds more than a row.
fn tile_for_count(image: [u32; 2], count: u32, aspect: [u32; 2], is_relaxed: bool) -> Option<[u32; 2]> {
    // In units of the ratio's smallest whole tile, every tile is square.
    let divisor = greatest_common_divisor(aspect[0], aspect[1]);
    let unit = [aspect[0] / divisor, aspect[1] / divisor];
    if !fits(image, unit) {
        return None;
    }
    let units = [image[0] / unit[0], image[1] / unit[1]];
    let largest_tile = greatest_common_divisor(units[0], units[1]);
    let [columns, rows] = [units[0] / largest_tile, units[1] / largest_tile].map(u64::from);

    // The fewest splits that give enough tiles.
    let least_square = u64::from(count).div_ceil(columns * rows);
    let splits = least_square.isqrt() + u64::from(least_square.isqrt().pow(2) < least_square);
    let blanks = columns * rows * splits * splits - u64::from(count);
    if blanks > 0 && !(is_relaxed && blanks < columns * splits) {
        return None;
    }

    let tile = side(largest_tile, u32::try_from(splits).ok()?)?;
    Some([tile * unit[0], tile * unit[1]])
}

/// Returns the largest number that divides both, neither of which is 0.
const fn greatest_common_divisor(mut a: u32, mut b: u32) -> u32 {
    while b > 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: [u32; 2] = [1, 1];

    /// Returns the tiles' size and count, and the grid, or `None` if the image can't be divided like this.
    fn divide(tiling: Tiling, image: [u32; 2]) -> Option<([u32; 2], u64, [u32; 2])> {
        tiling.divide(image, 1).ok().map(|division| (division.size, division.layers, division.grid))
    }

    #[test]
    fn a_count_of_tiles_takes_any_grid_at_any_resolution() {
        let tiling = Tiling::tiles(24, SQUARE);
        for tile in [16, 64, 80, 128] {
            for (columns, rows) in [(3, 8), (8, 3), (4, 6), (24, 1), (1, 24)] {
                assert_eq!(divide(tiling, [columns * tile, rows * tile]), Some(([tile, tile], 24, [columns, rows])));
            }
            for (columns, rows) in [(4, 4), (5, 5), (3, 9), (6, 8)] {
                assert_eq!(divide(tiling, [columns * tile, rows * tile]), None, "{columns} by {rows}");
            }
        }
        // The same image as 3 by 8 at twice the resolution.
        assert_eq!(divide(tiling, [6 * 64, 16 * 64]), Some(([128, 128], 24, [3, 8])));
    }

    #[test]
    fn tiles_that_are_not_square_keep_their_shape() {
        // However the ratio is written.
        for aspect in [[2, 3], [4, 6]] {
            assert_eq!(divide(Tiling::tiles(24, aspect), [4 * 32, 6 * 48]), Some(([32, 48], 24, [4, 6])));
        }
        // The same image has no grid of 24 square ones.
        assert_eq!(divide(Tiling::tiles(24, SQUARE), [4 * 32, 6 * 48]), None);
        assert_eq!(divide(Tiling::tiles(1, [16, 9]), [1920, 1080]), Some(([1920, 1080], 1, [1, 1])));
        assert_eq!(divide(Tiling::tiles(1, [16, 9]), [1920, 1081]), None);
    }

    #[test]
    fn relaxed_tiles_can_have_less_than_a_row_of_blanks() {
        let tiling = Tiling::tiles(24, SQUARE).relaxed();
        assert_eq!(divide(tiling, [5 * 64, 5 * 64]), Some(([64, 64], 24, [5, 5])));
        assert_eq!(divide(tiling, [3 * 64, 8 * 64]), Some(([64, 64], 24, [3, 8])));
        // More blanks than there are rows.
        assert_eq!(divide(Tiling::tiles(20, SQUARE).relaxed(), [8 * 64, 3 * 64]), Some(([64, 64], 20, [8, 3])));
        // A whole row of them.
        assert_eq!(divide(tiling, [3 * 64, 9 * 64]), None);
        assert_eq!(divide(tiling, [4 * 64, 4 * 64]), None);
    }

    #[test]
    fn only_one_grid_ever_fits_and_it_is_the_one_found() {
        for aspect in [[1, 1], [2, 3], [3, 1]] {
            for width in 1..=48_u32 {
                for height in 1..=48_u32 {
                    // Every grid of tiles this shape, by trying each width.
                    let grids: Vec<_> = (1..=width)
                        .filter_map(|tile| Some([tile, other_side(tile, aspect[0], aspect[1])?]))
                        .filter(|tile| fits([width, height], *tile))
                        .map(|tile| (tile, width / tile[0], height / tile[1]))
                        .collect();
                    for count in 1..=30 {
                        for is_relaxed in [false, true] {
                            let most_blanks = |columns: u32| if is_relaxed { columns - 1 } else { 0 };
                            let fitting: Vec<_> = grids
                                .iter()
                                .filter(|(_, columns, rows)| {
                                    (count..=count + most_blanks(*columns)).contains(&(columns * rows))
                                })
                                .map(|(tile, ..)| *tile)
                                .collect();
                            assert!(fitting.len() <= 1, "{width}×{height} {aspect:?} {count}: {fitting:?}");
                            let found = tile_for_count([width, height], count, aspect, is_relaxed);
                            assert_eq!(found, fitting.first().copied(), "{width}×{height} {aspect:?} {count}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn rows_and_columns_fix_one_side_and_leave_the_other_to_the_sheet() {
        for tile in [32, 64] {
            for length in [1, 7, 20] {
                let layers = u64::from(length) * 18;
                let rows = divide(Tiling::rows(18, SQUARE), [length * tile, 18 * tile]);
                assert_eq!(rows, Some(([tile, tile], layers, [length, 18])));
                let columns = divide(Tiling::columns(18, SQUARE), [18 * tile, length * tile]);
                assert_eq!(columns, Some(([tile, tile], layers, [18, length])));
            }
        }
        assert_eq!(divide(Tiling::rows(2, [2, 3]), [5 * 32, 2 * 48]), Some(([32, 48], 10, [5, 2])));
        assert_eq!(divide(Tiling::columns(5, [2, 3]), [5 * 32, 2 * 48]), Some(([32, 48], 10, [5, 2])));

        // Rows that aren't whole pixels, a width that isn't, and a sheet that isn't whole tiles long.
        assert_eq!(divide(Tiling::rows(18, SQUARE), [64, 18 * 64 + 1]), None);
        assert_eq!(divide(Tiling::rows(1, [1, 2]), [64, 65]), None);
        assert_eq!(divide(Tiling::rows(18, SQUARE), [7 * 64 + 1, 18 * 64]), None);
        assert_eq!(divide(Tiling::columns(18, SQUARE), [18 * 64, 65]), None);
        // More rows than pixels.
        assert_eq!(divide(Tiling::rows(18, SQUARE), [8, 8]), None);
    }

    #[test]
    fn tiles_of_a_set_size_are_however_many_fit() {
        let tiling = Tiling::tiles_of_size(64, 32);
        assert_eq!(divide(tiling, [64 * 5, 32 * 3]), Some(([64, 32], 15, [5, 3])));
        assert_eq!(divide(tiling, [64 * 5, 32 * 3 + 1]), None);
        assert_eq!(divide(tiling, [32, 32]), None);
    }

    #[test]
    fn stored_layers_are_taken_as_they_are() {
        let stored = |tiling: Tiling, depth| tiling.divide([8, 4], depth).map(|division| division.layers);
        assert_eq!(stored(Tiling::NONE, 6), Ok(6));
        assert_eq!(stored(Tiling::NONE, 1), Ok(1));
        // They can't be cut up as well.
        assert_eq!(stored(Tiling::tiles_of_size(4, 4), 6), Err(ShapeProblem::AlreadyLayers));
        assert_eq!(stored(Tiling::rows(1, SQUARE), 6), Err(ShapeProblem::AlreadyLayers));
    }

    #[test]
    fn a_first_few_ignores_the_rest_and_needs_enough() {
        assert_eq!(divide(Tiling::columns(1, SQUARE).first(4), [64, 64 * 9]), Some(([64, 64], 4, [1, 9])));
        assert_eq!(divide(Tiling::columns(1, SQUARE).first(9), [64, 64 * 9]), Some(([64, 64], 9, [1, 9])));
        let too_few = ShapeProblem::TooFewLayers { found: 9, needed: 10 };
        assert_eq!(Tiling::columns(1, SQUARE).first(10).divide([64, 64 * 9], 1), Err(too_few));
        assert_eq!(Tiling::NONE.first(4).divide([8, 4], 6).map(|division| division.layers), Ok(4));
    }

    #[test]
    fn the_largest_images_do_not_overflow() {
        let image = [u32::MAX, u32::MAX - 1];
        assert_eq!(divide(Tiling::tiles(u32::MAX, SQUARE).relaxed(), image), None);
        assert_eq!(divide(Tiling::rows(1, [u32::MAX, 1]), image), None);
        let every_pixel = u64::from(u32::MAX) * u64::from(u32::MAX - 1);
        assert_eq!(divide(Tiling::tiles_of_size(1, 1), image), Some(([1, 1], every_pixel, image)));
    }
}
