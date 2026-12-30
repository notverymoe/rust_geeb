//! The pictures: a pattern with detail at every scale, so each mip level that arrives shows.

/// Which sizes there are, in pixels a side, and how many textures of each.
pub(crate) const SIZES: [(u32, usize); 4] = [(2048, 4), (1024, 16), (512, 32), (256, 44)];

/// How many textures there are.
pub(crate) const COUNT: usize = 96;

/// Returns the size of texture `index`, with the sizes mixed so that the large ones are spread through the order.
pub(crate) const fn size_of(index: usize) -> u32 {
    match index % 24 {
        0 => 2048,
        1 | 7 | 13 | 19 => 1024,
        4 | 6 | 10 | 12 | 16 | 18 | 21 | 22 => 512,
        _ => 256,
    }
}

/// Returns a square picture of `side` pixels, a power of two, as RGBA8 with every mip level, largest first.
pub(crate) fn picture(side: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(side as usize * side as usize * 16 / 3 + 4);
    for y in 0..side {
        for x in 0..side {
            // Each bit is a checkerboard, of squares from one pixel to 128, and all show equally.
            let checkers = ((x ^ y) & 0xff).count_ones() * 31;
            data.extend([
                checkers as u8,
                (checkers / 2 + x * 127 / side) as u8,
                (checkers / 2 + y * 127 / side) as u8,
                255,
            ]);
        }
    }

    let (mut start, mut side) = (0, side as usize);
    while side > 1 {
        let half = side / 2;
        for y in 0..half {
            for x in 0..half {
                for channel in 0..4 {
                    let at = |dx, dy| start + ((y * 2 + dy) * side + x * 2 + dx) * 4 + channel;
                    let sum: u32 = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)].map(|at| u32::from(data[at])).iter().sum();
                    data.push((sum / 4) as u8);
                }
            }
        }
        start += side * side * 4;
        side = half;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_has_as_many_of_each_size_as_the_table() {
        for (size, count) in SIZES {
            assert_eq!((0..COUNT).filter(|&index| size_of(index) == size).count(), count, "{size}");
        }
        assert_eq!(SIZES.iter().map(|&(_, count)| count).sum::<usize>(), COUNT);
    }

    #[test]
    fn a_picture_has_every_mip_level() {
        let data = picture(8);
        assert_eq!(data.len(), (64 + 16 + 4 + 1) * 4);
        assert_eq!(data[data.len() - 1], 255);
    }
}
