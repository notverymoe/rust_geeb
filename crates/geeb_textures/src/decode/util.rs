//! The two steps between a decoded row and the texture, shared by every format:
//!
//! 1. [`RowConverter`] turns a row's samples into the texture's type. It leaves the channels alone.
//! 2. [`PixelWriter`] puts the channels one image fills into the texture. It leaves the others alone, so several
//!    images can fill the same texture. A [`Placement`] tells it where each pixel goes.
//!
//! Keeping them apart means each only has to know about one thing. The first cares about types and not channels,
//! and the second about channels and not types, beyond how many bytes a sample is.
//!
//! Samples in the texture are little-endian.

use std::sync::LazyLock;

use half::{f16, slice::HalfFloatSliceExt};

use crate::{
    load::{Format, TexMap, TexMapRgba},
    probe::{ChannelOrder, Channels},
};

use super::placement::{Line, Placement};

/// The type of the samples a decoder gives.
///
/// This is about what comes out of the decoder rather than what the file holds, which its header describes. PNG
/// gives 8 bits for a 1-bit image, for example.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code, reason = "a format only gives some of these, so a build with few formats doesn't use them all")]
pub(crate) enum Samples {
    /// 0 to 255, standing for 0 to 1.
    U8,
    /// 0 to 65535, standing for 0 to 1.
    U16Le,
    /// The same, with the high byte first, as PNG gives them.
    U16Be,
    F16Le,
    F32Le,
}

/// Turns rows of samples into a texture's type.
pub(crate) struct RowConverter {
    from: Samples,

    /// How many bytes a sample of the texture is. 1 is an integer, and 2 and 4 are floats.
    to_bytes: u32,

    /// The last row converted, kept to reuse its allocation.
    converted: Vec<u8>,
}

impl RowConverter {
    /// Returns a converter from what a decoder gives to `format`.
    ///
    /// # Panics
    ///
    /// If the format is 8-bit and the samples aren't, which a load rejects from the header.
    pub(crate) fn new(from: Samples, format: Format) -> Self {
        let to_bytes = format.sample_bytes();
        assert!(to_bytes > 1 || from == Samples::U8, "a load rejects {from:?} samples for an 8-bit format");
        Self { from, to_bytes, converted: Vec::new() }
    }

    /// Returns a row's samples in the texture's type. If they already are, it's the same row.
    pub(crate) fn convert<'a>(&'a mut self, row: &'a [u8]) -> &'a [u8] {
        let out = &mut self.converted;
        out.clear();

        match (self.from, self.to_bytes) {
            (Samples::U8, 2) => {
                let table = &*U8_TO_F16;
                convert_row(row, out, |[value]: [u8; 1]| table[usize::from(value)]);
            }
            (Samples::U16Le, 2) => convert_row_to_f16(row, out, |bytes| unorm16(u16::from_le_bytes(bytes))),
            (Samples::U16Be, 2) => convert_row_to_f16(row, out, |bytes| unorm16(u16::from_be_bytes(bytes))),
            (Samples::F32Le, 2) => convert_row_to_f16(row, out, f32::from_le_bytes),

            (Samples::U8, 4) => convert_row(row, out, |[value]: [u8; 1]| unorm8(value).to_le_bytes()),
            (Samples::U16Le, 4) => convert_row(row, out, |bytes| unorm16(u16::from_le_bytes(bytes)).to_le_bytes()),
            (Samples::U16Be, 4) => convert_row(row, out, |bytes| unorm16(u16::from_be_bytes(bytes)).to_le_bytes()),
            (Samples::F16Le, 4) => convert_row(row, out, |bytes| f16::from_le_bytes(bytes).to_f32().to_le_bytes()),

            // The same type on both sides.
            _ => return row,
        }
        out
    }
}

/// Adds every sample in `row` to `converted`, changed by `convert`, from `FROM` bytes each to `TO`.
fn convert_row<const FROM: usize, const TO: usize>(
    row: &[u8],
    converted: &mut Vec<u8>,
    convert: impl Fn([u8; FROM]) -> [u8; TO],
) {
    let (samples, rest) = row.as_chunks::<FROM>();
    debug_assert!(rest.is_empty(), "a row is whole samples");
    converted.extend(samples.iter().flat_map(|sample| convert(*sample)));
}

/// Returns what an 8-bit sample stands for, from 0 to 1.
fn unorm8(value: u8) -> f32 {
    f32::from(value) / f32::from(u8::MAX)
}

/// Returns what a 16-bit sample stands for, from 0 to 1.
fn unorm16(value: u16) -> f32 {
    f32::from(value) / f32::from(u16::MAX)
}

/// Adds every sample in `row` to `converted` as the nearest 16-bit float, from `FROM` bytes each, which `to_f32`
/// reads.
///
/// Values past the largest become it, since infinity spreads through any blur that touches it, and bright suns get
/// there.
fn convert_row_to_f16<const FROM: usize>(row: &[u8], converted: &mut Vec<u8>, to_f32: impl Fn([u8; FROM]) -> f32) {
    // Many at once, since `half` looks up what the CPU can do on every call.
    const BATCH: usize = 64;
    let mut floats = [0.0; BATCH];
    let mut halves = [f16::ZERO; BATCH];

    let (samples, rest) = row.as_chunks::<FROM>();
    debug_assert!(rest.is_empty(), "a row is whole samples");
    for samples in samples.chunks(BATCH) {
        let (floats, halves) = (&mut floats[..samples.len()], &mut halves[..samples.len()]);
        for (float, sample) in floats.iter_mut().zip(samples) {
            *float = to_f32(*sample).clamp(f16::MIN.to_f32_const(), f16::MAX.to_f32_const());
        }
        halves.convert_from_f32_slice(floats);
        converted.extend(halves.iter().flat_map(|half| half.to_le_bytes()));
    }
}

/// Every 8-bit sample as a 16-bit float's bytes.
static U8_TO_F16: LazyLock<[[u8; 2]; 256]> =
    LazyLock::new(|| std::array::from_fn(|value| f16::from_f32(unorm8(value as u8)).to_le_bytes()));

/// Puts one image's channels into a texture's pixels.
pub(crate) struct PixelWriter {
    /// What goes into each of the texture's channels, or `None` for one this image leaves alone.
    channels: [Option<ChannelValue>; 4],

    /// How many bytes a pixel of the image is, once converted.
    image_pixel: usize,

    /// How many bytes a pixel of the texture is.
    texture_pixel: usize,

    /// How many bytes a sample is in both.
    sample_bytes: usize,

    /// Whether the image's pixels are the texture's as they are.
    is_copy: bool,
}

/// What goes into a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChannelValue {
    /// This sample of the image's pixel, counted from 0.
    Sample(usize),

    /// 1, whatever the image holds.
    One,
}

impl PixelWriter {
    /// Returns the writer for a load's `image`th image, whose decoder gives pixels with these channels.
    ///
    /// Channels that are always 0 aren't written, since the texture starts out as zeros. The first image writes the
    /// ones that are always 1.
    pub(crate) fn new(format: Format, image: u8, channels: Channels, order: ChannelOrder) -> Self {
        let TexMapRgba { r, g, b, a } = format.mapping();
        let texture_channels = format.channels().count() as usize;
        let image_channels = channels.count() as usize;
        let sample_bytes = format.sample_bytes() as usize;

        let mut values = [r, g, b, a].map(|source| channel_value(source, image, channels, order));
        // The mapping also says what a shader reads from the channels the texture doesn't have.
        values[texture_channels..].fill(None);

        let is_copy = image_channels == texture_channels
            && (0..texture_channels).all(|channel| values[channel] == Some(ChannelValue::Sample(channel)));
        Self {
            channels: values,
            image_pixel: image_channels * sample_bytes,
            texture_pixel: texture_channels * sample_bytes,
            sample_bytes,
            is_copy,
        }
    }

    /// Returns the same writer for images whose pixels are always four samples, and the fourth is ignored.
    #[cfg_attr(not(all(target_family = "wasm", target_os = "unknown")), allow(dead_code, reason = "only browsers do"))]
    pub(crate) const fn with_padding(self) -> Self {
        Self { image_pixel: 4 * self.sample_bytes, is_copy: false, ..self }
    }

    /// Writes a line of pixels, whose samples have been converted, to their places in the texture.
    ///
    /// # Panics
    ///
    /// If any of them would be outside the texture.
    pub(crate) fn write_line(&self, texture: &mut [u8], placement: &Placement, line: Line, pixels: &[u8]) {
        for run in placement.runs(line, pixels.len() / self.image_pixel) {
            let pixels = &pixels[run.pixels.start * self.image_pixel..run.pixels.end * self.image_pixel];
            self.write(texture, run.start, run.step, pixels);
        }
    }

    /// Writes `pixels`, whose samples have been converted, into the texture. The first goes to the byte at `start`,
    /// and each one after it `step` bytes further on, which is negative for pixels that run backwards.
    ///
    /// # Panics
    ///
    /// If any of them would be outside the texture.
    pub(crate) fn write(&self, texture: &mut [u8], start: usize, step: isize, pixels: &[u8]) {
        debug_assert!(pixels.len().is_multiple_of(self.image_pixel), "these are whole pixels");
        let is_side_by_side = step == self.texture_pixel as isize;

        if self.is_copy && is_side_by_side {
            texture[start..start + pixels.len()].copy_from_slice(pixels);
            return;
        }
        match self.sample_bytes {
            1 => self.write_channels::<1>(texture, start, step, pixels, [0xFF]),
            2 => self.write_channels::<2>(texture, start, step, pixels, f16::ONE.to_le_bytes()),
            4 => self.write_channels::<4>(texture, start, step, pixels, 1.0_f32.to_le_bytes()),
            bytes => unreachable!("no format has samples of {bytes} bytes"),
        }
    }

    /// Writes pixels a channel at a time, for samples of `BYTES` bytes, where `one` is a 1.
    fn write_channels<const BYTES: usize>(
        &self,
        texture: &mut [u8],
        start: usize,
        step: isize,
        pixels: &[u8],
        one: [u8; BYTES],
    ) {
        for (channel, value) in self.channels.into_iter().enumerate() {
            let Some(value) = value else { continue };
            let start = start + channel * BYTES;

            for (index, pixel) in pixels.chunks_exact(self.image_pixel).enumerate() {
                let sample = match value {
                    ChannelValue::Sample(sample) => &pixel[sample * BYTES..][..BYTES],
                    ChannelValue::One => &one,
                };
                let at = start.wrapping_add_signed(index as isize * step);
                texture[at..][..BYTES].copy_from_slice(sample);
            }
        }
    }
}

/// Returns what the `image`th image puts in a channel that's mapped to `source`, or `None` if it leaves it alone.
fn channel_value(source: TexMap, image: u8, channels: Channels, order: ChannelOrder) -> Option<ChannelValue> {
    use ChannelValue::{One, Sample};

    let (red, blue) = match order {
        ChannelOrder::Rgb => (0, 2),
        ChannelOrder::Bgr => (2, 0),
    };
    match source {
        TexMap::Zero => None,
        TexMap::One => (image == 0).then_some(One),
        TexMap::R(from) | TexMap::G(from) | TexMap::B(from) | TexMap::A(from) if from != image => None,

        // Grey is all three colours.
        TexMap::R(_) | TexMap::G(_) | TexMap::B(_) if matches!(channels, Channels::Grey | Channels::GreyAlpha) => {
            Some(Sample(0))
        }
        TexMap::R(_) => Some(Sample(red)),
        TexMap::G(_) => Some(Sample(1)),
        // A colour the image doesn't have is 0.
        TexMap::B(_) if channels == Channels::Rg => None,
        TexMap::B(_) => Some(Sample(blue)),

        TexMap::A(_) => match channels {
            Channels::GreyAlpha => Some(Sample(1)),
            Channels::Rgba => Some(Sample(3)),
            // An alpha it doesn't have is 1.
            Channels::Grey | Channels::Rg | Channels::Rgb => Some(One),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{TexMapR, TexMapRg};

    const R8: Format = Format::R8Unorm(TexMapR::R);
    const R16F: Format = Format::R16Float(TexMapR::R);
    const R32F: Format = Format::R32Float(TexMapR::R);

    /// Converts 16-bit samples to `f32`, having checked that they're the same from either byte order.
    fn u16_to_f32(values: &[u16]) -> Vec<f32> {
        let little: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
        let big: Vec<u8> = values.iter().flat_map(|value| value.to_be_bytes()).collect();
        let little = floats(RowConverter::new(Samples::U16Le, R32F).convert(&little));
        assert_eq!(little, floats(RowConverter::new(Samples::U16Be, R32F).convert(&big)));
        little
    }

    /// Reads bytes as `f32`.
    fn floats(bytes: &[u8]) -> Vec<f32> {
        bytes.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
    }

    /// Reads bytes as `f16`.
    fn halves(bytes: &[u8]) -> Vec<f16> {
        bytes.as_chunks().0.iter().map(|bytes| f16::from_le_bytes(*bytes)).collect()
    }

    /// Returns a 2-pixel texture after writing 2 pixels of an image with these channels.
    fn written(format: Format, image: u8, channels: Channels, order: ChannelOrder, pixels: &[u8]) -> Vec<u8> {
        let mut texture = vec![0; 2 * format.pixel_bytes() as usize];
        let step = format.pixel_bytes() as isize;
        PixelWriter::new(format, image, channels, order).write(&mut texture, 0, step, pixels);
        texture
    }

    #[test]
    fn samples_already_in_the_textures_type_are_the_same_row() {
        for (from, format) in [(Samples::U8, R8), (Samples::F16Le, R16F), (Samples::F32Le, R32F)] {
            let row = [1, 2, 3, 4];
            assert!(std::ptr::eq(RowConverter::new(from, format).convert(&row), &raw const row[..]), "{from:?}");
        }
    }

    #[test]
    fn integers_become_floats_from_0_to_1() {
        assert_eq!(u16_to_f32(&[0, u16::MAX]), [0.0, 1.0]);
        // Every value can be told apart, and turned back into itself.
        let every: Vec<u16> = (0..=u16::MAX).collect();
        let back: Vec<u16> = u16_to_f32(&every).into_iter().map(|value| (value * 65535.0).round() as u16).collect();
        assert_eq!(back, every);

        let every: Vec<u8> = (0..=u8::MAX).collect();
        let as_f32 = floats(RowConverter::new(Samples::U8, R32F).convert(&every));
        assert_eq!((as_f32[0], as_f32[255]), (0.0, 1.0));
        let as_f16 = halves(RowConverter::new(Samples::U8, R16F).convert(&every));
        assert!(as_f32.iter().zip(as_f16).all(|(f32, f16)| f16::from_f32(*f32) == f16));
    }

    #[test]
    fn floats_change_width_without_becoming_infinite() {
        let values = [0.0, 0.5, -2.0, 1e9, -1e9, f32::INFINITY];
        let row: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
        let largest = f16::MAX.to_f32();
        let mut converter = RowConverter::new(Samples::F32Le, R16F);
        let converted: Vec<f32> = halves(converter.convert(&row)).into_iter().map(f16::to_f32).collect();
        assert_eq!(converted, [0.0, 0.5, -2.0, largest, -largest, largest]);

        // 16-bit integers, from either byte order.
        for (from, row) in
            [(Samples::U16Le, [0, 0, 0xFF, 0xFF, 0, 0x80]), (Samples::U16Be, [0, 0, 0xFF, 0xFF, 0x80, 0])]
        {
            let expected = [f16::ZERO, f16::ONE, f16::from_f32(32768.0 / 65535.0)];
            assert_eq!(halves(RowConverter::new(from, R16F).convert(&row)), expected, "{from:?}");
        }

        let row: Vec<u8> = [0.5, -2.0].into_iter().flat_map(|value| f16::from_f32(value).to_le_bytes()).collect();
        assert_eq!(floats(RowConverter::new(Samples::F16Le, R32F).convert(&row)), [0.5, -2.0]);
    }

    #[test]
    fn rows_of_any_length_convert_to_16_bit_floats() {
        // Around the size of a batch.
        for length in [1, 63, 64, 65, 200] {
            let values: Vec<f32> = (0..length).map(|value| value as f32).collect();
            let row: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes()).collect();
            let converted: Vec<f32> =
                halves(RowConverter::new(Samples::F32Le, R16F).convert(&row)).into_iter().map(f16::to_f32).collect();
            assert_eq!(converted, values);
        }
    }

    #[test]
    fn a_converter_only_gives_the_last_row() {
        let mut converter = RowConverter::new(Samples::U8, R32F);
        assert_eq!(converter.convert(&[255; 8]).len(), 32);
        assert_eq!(floats(converter.convert(&[0, 255])), [0.0, 1.0]);
    }

    #[test]
    #[should_panic(expected = "rejects U16Le samples for an 8-bit format")]
    fn more_than_8_bits_never_reach_an_8_bit_format() {
        RowConverter::new(Samples::U16Le, R8);
    }

    #[test]
    fn every_images_channels_read_as_rgba() {
        let rgba = Format::Rgba8Unorm(TexMapRgba::RGBA);
        for (channels, order, pixels, expected) in [
            (Channels::Grey, ChannelOrder::Rgb, [1, 2].as_slice(), [1, 1, 1, 255, 2, 2, 2, 255]),
            (Channels::GreyAlpha, ChannelOrder::Rgb, &[1, 9, 2, 8], [1, 1, 1, 9, 2, 2, 2, 8]),
            (Channels::Rg, ChannelOrder::Rgb, &[1, 2, 3, 4], [1, 2, 0, 255, 3, 4, 0, 255]),
            (Channels::Rgb, ChannelOrder::Rgb, &[1, 2, 3, 4, 5, 6], [1, 2, 3, 255, 4, 5, 6, 255]),
            (Channels::Rgb, ChannelOrder::Bgr, &[1, 2, 3, 4, 5, 6], [3, 2, 1, 255, 6, 5, 4, 255]),
            (Channels::Rgba, ChannelOrder::Rgb, &[1, 2, 3, 4, 5, 6, 7, 8], [1, 2, 3, 4, 5, 6, 7, 8]),
            (Channels::Rgba, ChannelOrder::Bgr, &[1, 2, 3, 4, 5, 6, 7, 8], [3, 2, 1, 4, 7, 6, 5, 8]),
        ] {
            assert_eq!(written(rgba, 0, channels, order, pixels), expected, "{channels:?} {order:?}");
        }
    }

    #[test]
    fn padding_is_never_read_as_alpha() {
        let rgba = Format::Rgba8Unorm(TexMapRgba::RGBA);
        let writer = PixelWriter::new(rgba, 0, Channels::Rgb, ChannelOrder::Bgr).with_padding();
        let mut texture = [0; 8];
        writer.write(&mut texture, 0, 4, &[1, 2, 3, 77, 4, 5, 6, 88]);
        assert_eq!(texture, [3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn a_texture_with_fewer_channels_drops_the_rest() {
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(written(R8, 0, Channels::Rgba, ChannelOrder::Rgb, &pixels), [1, 5]);
        let rg = Format::Rg8Unorm(TexMapRg::RG);
        assert_eq!(written(rg, 0, Channels::Rgba, ChannelOrder::Bgr, &pixels), [3, 2, 7, 6]);
    }

    #[test]
    fn packed_images_leave_each_others_channels_alone() {
        // Three grey images, the last of which is stored as RGB, and an alpha that's always 1.
        let format = Format::Rgba8Unorm(TexMapRgba::from([0, 1, 2]));
        let images = [(Channels::Grey, [10, 11].as_slice()), (Channels::Grey, &[20, 21]), (Channels::Rgb, &[30; 6])];
        // The order they're written in doesn't matter.
        for order in [[0, 1, 2], [2, 0, 1]] {
            let mut texture = vec![0; 8];
            for image in order {
                let (channels, pixels) = images[image];
                PixelWriter::new(format, image as u8, channels, ChannelOrder::Rgb).write(&mut texture, 0, 4, pixels);
            }
            assert_eq!(texture, [10, 20, 30, 255, 11, 21, 30, 255]);
        }
    }

    #[test]
    fn constants_are_ones_in_the_textures_type() {
        let mapping = TexMapRgba { r: TexMap::R(0), g: TexMap::Zero, b: TexMap::One, a: TexMap::One };
        let half = |value| f16::from_f32(value).to_le_bytes();
        let pixels = [half(0.25), half(0.5)].concat();
        let texture = written(Format::Rgba16Float(mapping), 0, Channels::Grey, ChannelOrder::Rgb, &pixels);
        assert_eq!(
            halves(&texture).into_iter().map(f16::to_f32).collect::<Vec<_>>(),
            [0.25, 0., 1., 1., 0.5, 0., 1., 1.]
        );

        let pixels = [0.25_f32.to_le_bytes(), 0.5_f32.to_le_bytes()].concat();
        let texture = written(Format::Rgba32Float(mapping), 0, Channels::Grey, ChannelOrder::Rgb, &pixels);
        assert_eq!(floats(&texture), [0.25, 0., 1., 1., 0.5, 0., 1., 1.]);
    }

    #[test]
    fn pixels_can_be_spaced_out_and_run_backwards() {
        // Both the copied layout and one that isn't.
        for (channels, pixels) in [(Channels::Rg, [1, 2, 3, 4].as_slice()), (Channels::Rgb, &[1, 2, 9, 3, 4, 9])] {
            let writer = PixelWriter::new(Format::Rg8Unorm(TexMapRg::RG), 0, channels, ChannelOrder::Rgb);
            let mut texture = [0; 8];
            writer.write(&mut texture, 2, 4, pixels);
            assert_eq!(texture, [0, 0, 1, 2, 0, 0, 3, 4], "{channels:?}");
            let mut texture = [0; 8];
            writer.write(&mut texture, 4, -4, pixels);
            assert_eq!(texture, [3, 4, 0, 0, 1, 2, 0, 0], "{channels:?}");
        }
    }

    #[test]
    #[should_panic(expected = "out of range")]
    fn a_pixel_before_the_texture_panics_rather_than_wrapping() {
        PixelWriter::new(R8, 0, Channels::Grey, ChannelOrder::Rgb).write(&mut [0; 4], 0, -1, &[1, 2]);
    }

    #[test]
    fn channels_of_several_bytes_go_to_their_places() {
        let pixels: Vec<u8> = (1..=6_u8).flat_map(|value| f32::from(value).to_le_bytes()).collect();
        let format = Format::Rgba32Float(TexMapRgba::RGBA);
        let rgb = written(format, 0, Channels::Rgb, ChannelOrder::Rgb, &pixels);
        assert_eq!(floats(&rgb), [1., 2., 3., 1., 4., 5., 6., 1.]);
        let bgr = written(format, 0, Channels::Rgb, ChannelOrder::Bgr, &pixels);
        assert_eq!(floats(&bgr), [3., 2., 1., 1., 6., 5., 4., 1.]);
    }
}
