use std::fmt;

use crate::{
    error::{ShapeProblem, UnsupportedReason},
    limits::Limits,
    load::{TextureShape, Tiling},
    probe::ImageHeaderInfo,
};

/// The kind of texture an image is loaded for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Takes an image of any shape, read row after row.
    D1,
    /// Takes a single image, as it is.
    D2,
    /// Takes a sheet of tiles and keeps it whole, only checking that the tiles fit and reporting their grid.
    ///
    /// It can hold far more tiles than an array has layers, but nothing keeps them apart: filtering at a tile's edge
    /// reads its neighbour, and smaller mip levels blend them together. The cart has to sample with that in mind.
    D2Sheet(Tiling),
    /// Takes images of any shape, cut into layers.
    D2Array(Tiling),
    /// Takes six square images, or one holding six square faces: a strip of them, or a 3×2 or 2×3 grid.
    Cubemap,
    /// Takes images of any shape, cut into slices.
    D3(Tiling),
}

impl Target {
    /// Returns the shape of the texture an image makes, or why it can't be this kind within `limits`.
    pub(crate) fn texture_shape(
        self,
        limits: &Limits,
        info: &ImageHeaderInfo,
    ) -> Result<TextureShape, UnsupportedReason> {
        let (size, grid) = self.size(info).map_err(|problem| {
            let [width, height] = info.upright_size();
            UnsupportedReason::WrongShape { size: [width, height, info.depth], problem }
        })?;

        let limit = self.largest_size(limits);
        if size.iter().zip(limit).any(|(&size, limit)| size > u64::from(limit)) {
            return Err(UnsupportedReason::TooLarge { target: self, size, limit });
        }
        // None is over its limit, which is a `u32`.
        let size = size.map(|side| side as u32);

        // A 1D texture holds the whole image, one row after another.
        let tile = if self == Target::D1 { info.upright_size() } else { [size[0], size[1]] };
        let mip_levels = if self.takes_mips(info, size[2], grid) { info.mip_levels } else { 1 };
        Ok(TextureShape { size, tile, grid, mip_levels, mips_halve_depth: matches!(self, Target::D3(_)) })
    }

    /// Returns whether an image's smaller mip levels can be this texture's too, where it has `depth` layers or
    /// slices from a grid of tiles.
    fn takes_mips(self, info: &ImageHeaderInfo, depth: u32, grid: [u32; 2]) -> bool {
        // A sheet's smaller levels blend its tiles together.
        let is_whole = grid == [1, 1];
        match self {
            // WebGPU gives them a single level.
            Target::D1 => false,
            Target::D2 | Target::D2Sheet(_) => true,
            Target::D2Array(_) | Target::Cubemap => is_whole && (info.depth == 1 || !info.mips_halve_depth),
            // Taking only some of the slices would need others in the smaller levels.
            Target::D3(_) => is_whole && depth == info.depth && (depth == 1 || info.mips_halve_depth),
        }
    }

    /// Returns the largest width, height and depth or layers this kind of texture can have.
    fn largest_size(self, limits: &Limits) -> [u32; 3] {
        let side_1d = limits.max_texture_dimension_1d.unwrap_or(u32::MAX);
        let side_2d = limits.max_texture_dimension_2d.unwrap_or(u32::MAX);
        let side_3d = limits.max_texture_dimension_3d.unwrap_or(u32::MAX);
        let layers = limits.max_texture_array_layers.unwrap_or(u32::MAX);
        match self {
            Target::D1 => [side_1d, 1, 1],
            Target::D2 | Target::D2Sheet(_) => [side_2d, side_2d, 1],
            Target::D2Array(_) => [side_2d, side_2d, layers],
            Target::Cubemap => [side_2d, side_2d, 6],
            Target::D3(_) => [side_3d, side_3d, side_3d],
        }
    }

    /// Returns the width, height, and depth or layers of the texture an image makes, once it's upright, and the
    /// grid of tiles it's cut into.
    fn size(self, info: &ImageHeaderInfo) -> Result<([u64; 3], [u32; 2]), ShapeProblem> {
        let upright = info.upright_size();
        let [width, height] = upright.map(u64::from);
        match self {
            Target::D1 => Ok(([width.saturating_mul(height).saturating_mul(info.depth.into()), 1, 1], [1, 1])),
            Target::D2 | Target::D2Sheet(_) if info.depth > 1 => Err(ShapeProblem::SeveralImages),
            Target::D2 => Ok(([width, height, 1], [1, 1])),
            Target::D2Sheet(tiling) => Ok(([width, height, 1], tiling.divide(upright, info.depth)?.grid)),
            Target::D2Array(tiling) | Target::D3(tiling) => {
                let division = tiling.divide(upright, info.depth)?;
                Ok(([division.size[0].into(), division.size[1].into(), division.layers], division.grid))
            }
            Target::Cubemap => {
                let (face, grid) = cubemap_face(upright, info.depth).ok_or(ShapeProblem::NotCubemap)?;
                Ok(([face.into(), face.into(), 6], grid))
            }
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Target::D1 => "a 1D texture",
            Target::D2 | Target::D2Sheet(_) => "a 2D texture",
            Target::D2Array(_) => "a 2D array",
            Target::Cubemap => "a cubemap",
            Target::D3(_) => "a 3D texture",
        })
    }
}

/// Returns the side of a cubemap's faces and the grid they're in, or `None` if the image doesn't hold six square ones.
fn cubemap_face([width, height]: [u32; 2], depth: u32) -> Option<(u32, [u32; 2])> {
    let grids: &[(u32, u32)] = match depth {
        6 => &[(1, 1)],
        1 => &[(6, 1), (1, 6), (3, 2), (2, 3)],
        _ => &[],
    };
    grids.iter().find_map(|&(columns, rows)| {
        let face = width / columns;
        let holds_faces = face * columns == width && face.checked_mul(rows) == Some(height);
        (holds_faces && face > 0).then_some((face, [columns, rows]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        limits::CompressionSupport,
        probe::{Orientation, testing::IMAGE},
    };

    /// WebGPU's default limits.
    const LIMITS: Limits = Limits {
        max_texture_bytes: Limits::DEFAULT_MAX_TEXTURE_BYTES,
        max_transient_bytes: Limits::DEFAULT_MAX_TRANSIENT_BYTES,
        max_texture_array_layers: Some(256),
        max_texture_dimension_1d: Some(8192),
        max_texture_dimension_2d: Some(8192),
        max_texture_dimension_3d: Some(2048),
        compressed_formats: CompressionSupport::empty(),
    };

    /// What came of checking an image.
    #[derive(Debug, PartialEq, Eq)]
    enum Outcome {
        Fits,
        WrongShape(ShapeProblem),
        TooLarge([u64; 3]),
    }
    use Outcome::{Fits, TooLarge, WrongShape};

    /// Checks an image of this size.
    fn check_within(limits: &Limits, target: Target, [width, height, depth]: [u32; 3]) -> Outcome {
        let info = ImageHeaderInfo { width, height, depth, ..IMAGE };
        match target.texture_shape(limits, &info) {
            Ok(_) => Fits,
            Err(UnsupportedReason::WrongShape { problem, .. }) => WrongShape(problem),
            Err(UnsupportedReason::TooLarge { size, .. }) => TooLarge(size),
            Err(reason) => panic!("{reason:?}"),
        }
    }

    /// Checks an image of this size against WebGPU's default limits.
    fn check(target: Target, size: [u32; 3]) -> Outcome {
        check_within(&LIMITS, target, size)
    }

    #[test]
    fn a_1d_texture_is_every_pixel_in_a_row() {
        assert_eq!(check(Target::D1, [8192, 1, 1]), Fits);
        assert_eq!(check(Target::D1, [64, 128, 1]), Fits);
        assert_eq!(check(Target::D1, [64, 129, 1]), TooLarge([8256, 1, 1]));
        assert_eq!(check(Target::D1, [u32::MAX; 3]), TooLarge([u64::MAX, 1, 1]));
    }

    #[test]
    fn a_2d_texture_is_one_image_with_both_sides_in_the_limit() {
        assert_eq!(check(Target::D2, [8192, 8192, 1]), Fits);
        // Fewer pixels than the largest, but a side that's too long.
        assert_eq!(check(Target::D2, [8193, 1, 1]), TooLarge([8193, 1, 1]));
        assert_eq!(check(Target::D2, [1, 8193, 1]), TooLarge([1, 8193, 1]));
        assert_eq!(check(Target::D2, [8, 8, 2]), WrongShape(ShapeProblem::SeveralImages));
    }

    #[test]
    fn a_2d_sheet_has_to_hold_its_tiles_but_stays_whole() {
        let sheet = Target::D2Sheet(Tiling::tiles_of_size(16, 16));
        let info = ImageHeaderInfo { width: 8192, height: 4096, mip_levels: 5, ..IMAGE };
        // More tiles than an array has layers, and the file's mips are still the whole sheet's.
        let shape = sheet.texture_shape(&LIMITS, &info).expect("the sheet fits");
        assert_eq!((shape.size, shape.tile), ([8192, 4096, 1], [8192, 4096]));
        assert_eq!((shape.grid, shape.mip_levels), ([512, 256], 5));

        assert_eq!(check(sheet, [100, 16, 1]), WrongShape(ShapeProblem::UnevenTiles { tile: [16, 16] }));
        assert_eq!(check(sheet, [16, 16, 2]), WrongShape(ShapeProblem::SeveralImages));
        // The sheet is limited rather than its tiles.
        assert_eq!(check(sheet, [8208, 16, 1]), TooLarge([8208, 16, 1]));
    }

    #[test]
    fn every_layer_takes_a_tile_of_the_upright_image() {
        let turned = ImageHeaderInfo { width: 256, height: 128, orientation: Orientation::Rotate90, ..IMAGE };
        for (target, tile) in [
            // Its only row holds all of the image's.
            (Target::D1, [128, 256]),
            (Target::D2, [128, 256]),
            (Target::D2Sheet(Tiling::rows(4, [1, 1])), [128, 256]),
            (Target::D2Array(Tiling::rows(4, [1, 1])), [64, 64]),
            (Target::D3(Tiling::columns(1, [1, 1])), [128, 128]),
        ] {
            let limits = LIMITS.with_unlimited_dimensions();
            let shape = target.texture_shape(&limits, &turned).expect("the image fits");
            assert_eq!(shape.tile, tile, "{target:?}");
        }
    }

    #[test]
    fn layers_are_limited_rather_than_the_sheet_they_came_from() {
        let sheet = Target::D2Array(Tiling::tiles_of_size(512, 512));
        assert_eq!(check(sheet, [512, 512 * 256, 1]), Fits);
        assert_eq!(check(sheet, [512, 512 * 257, 1]), TooLarge([512, 512, 257]));
        assert_eq!(check(Target::D2Array(Tiling::tiles_of_size(8193, 1)), [8193, 1, 1]), TooLarge([8193, 1, 1]));

        let stored = Target::D2Array(Tiling::NONE);
        assert_eq!(check(stored, [8192, 8192, 256]), Fits);
        assert_eq!(check(stored, [8, 8, 257]), TooLarge([8, 8, 257]));
        assert_eq!(check(stored, [16384, 8, 2]), TooLarge([16384, 8, 2]));
    }

    #[test]
    fn a_3d_textures_slices_have_its_own_limit() {
        let sheet = Target::D3(Tiling::columns(64, [1, 1]));
        assert_eq!(check(sheet, [64 * 128, 32 * 128, 1]), Fits);
        assert_eq!(check(sheet, [64 * 2049, 32 * 2049, 1]), TooLarge([2049, 2049, 2048]));
        assert_eq!(check(Target::D3(Tiling::NONE), [8, 8, 2049]), TooLarge([8, 8, 2049]));
    }

    #[test]
    fn a_cubemap_is_six_square_faces() {
        for size in [[48, 8, 1], [8, 48, 1], [24, 16, 1], [16, 24, 1], [8, 8, 6], [6, 1, 1]] {
            assert_eq!(check(Target::Cubemap, size), Fits, "{size:?}");
        }
        for size in
            [[8, 8, 1], [8, 8, 5], [8, 8, 12], [8, 4, 6], [49, 8, 1], [48, 9, 1], [25, 16, 1], [1, 1, 1], [48, 8, 6]]
        {
            assert_eq!(check(Target::Cubemap, size), WrongShape(ShapeProblem::NotCubemap), "{size:?}");
        }
        assert_eq!(check(Target::Cubemap, [8192 * 6, 8192, 1]), Fits);
        assert_eq!(check(Target::Cubemap, [8193 * 3, 8193 * 2, 1]), TooLarge([8193, 8193, 6]));
    }

    #[test]
    fn a_turned_sheet_is_cut_up_as_it_looks_upright() {
        let target = Target::D2Array(Tiling::rows(4, [1, 1]));
        let turned = ImageHeaderInfo { width: 256, height: 128, orientation: Orientation::Rotate90, ..IMAGE };
        assert_eq!(target.size(&turned), Ok(([64, 64, 8], [2, 4])));
        let upright = ImageHeaderInfo { orientation: Orientation::Rotate180, ..turned };
        assert_eq!(target.size(&upright), Ok(([32, 32, 32], [8, 4])));
    }

    #[test]
    fn turning_the_limits_off_leaves_the_shape_checks_on() {
        let limits = LIMITS.with_unlimited_dimensions();
        assert_eq!(check_within(&limits, Target::D2, [u32::MAX, u32::MAX, 1]), Fits);
        assert_eq!(check_within(&limits, Target::D2Array(Tiling::NONE), [u32::MAX; 3]), Fits);
        assert_eq!(check_within(&limits, Target::D2, [8, 8, 2]), WrongShape(ShapeProblem::SeveralImages));
        assert_eq!(check_within(&limits, Target::Cubemap, [8, 8, 3]), WrongShape(ShapeProblem::NotCubemap));
    }
}
