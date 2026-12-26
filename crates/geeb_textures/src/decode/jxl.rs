//! Decodes JPEG XL files.
//!
//! The decoder writes into a buffer of the whole image, in no particular order, so the rows can only be placed once
//! it's done. How much it does in one call depends on how much of the file it's given, so it's fed a little at a time
//! to yield in between.
//!
//! Colour comes out in the file's own encoding, whatever that is, with one exception: a lossy file whose encoding is
//! an ICC profile comes out as sRGB, or as linear light if it holds floats.

use geeb_core_jobs::yield_if_due;
use jxl::api::{Endianness, Event, JxlColorType, JxlDataFormat, JxlDecoder, JxlOutputBuffer, JxlPixelFormat};

use crate::{
    error::ImageError,
    load::Format,
    probe::{
        ChannelOrder, Channels, ImageHeaderInfo, SampleType,
        fmt_jxl::{image_error, options},
    },
};

use super::{
    placement::{Line, Placement},
    util::{PixelWriter, RowConverter, Samples},
};

/// How many bytes of the file the decoder is given at a time. Fewer doesn't shorten its longest call.
const FEED_BYTES: usize = 8 * 1024;

/// The alignment the decoder needs of its output, which is a sample's.
const OUTPUT_ALIGNMENT: usize = 4;

/// Decodes a file, whose probe gave `header`, into the texture.
pub(crate) async fn decode(
    dst: &mut [u8],
    src: &[u8],
    format: Format,
    header: &ImageHeaderInfo,
    placement: Placement,
    index: u8,
) -> Result<(), ImageError> {
    let mut decoder = JxlDecoder::new(options());
    let mut feed = Feed { file: src, start: 0, end: 0 };
    while !matches!(feed.process(&mut decoder, None)?, Event::BasicInfo) {}

    let (samples, data_format) = samples(header);
    let color_type = match header.channels {
        Channels::Grey => JxlColorType::Grayscale,
        Channels::GreyAlpha => JxlColorType::GrayscaleAlpha,
        Channels::Rgb => JxlColorType::Rgb,
        Channels::Rgba => JxlColorType::Rgba,
        Channels::Rg => unreachable!("a JPEG XL is grey or RGB"),
    };
    // Alpha comes with the colour, and nothing else is wanted.
    let extra_channels = decoder.basic_info().map_or(0, |info| info.extra_channels.len());
    decoder
        .set_pixel_format(JxlPixelFormat {
            color_type,
            color_data_format: Some(data_format),
            extra_channel_format: vec![None; extra_channels],
        })
        .map_err(|error| image_error(&error))?;

    let height = header.height as usize;
    let row_bytes = header.width as usize * color_type.samples_per_pixel() * data_format.bytes_per_sample();
    debug_assert!((row_bytes * height) as u64 <= header.transient_bytes, "the probe has counted this");
    let mut memory = vec![0; row_bytes * height + OUTPUT_ALIGNMENT];
    let start = memory.as_ptr().align_offset(OUTPUT_ALIGNMENT);
    let image = &mut memory[start..][..row_bytes * height];
    loop {
        let output = JxlOutputBuffer::new(image, height, row_bytes);
        if matches!(feed.process(&mut decoder, Some(output))?, Event::FrameComplete { .. } | Event::Complete) {
            break;
        }
        yield_if_due().await;
    }

    let mut converter = RowConverter::new(samples, format);
    let writer = PixelWriter::new(format, index, header.channels, ChannelOrder::Rgb);
    for (row, pixels) in image.chunks_exact(row_bytes).take(placement.rows()).enumerate() {
        let line = Line { row, first_column: 0, spacing: 1 };
        writer.write_line(dst, &placement, line, converter.convert(pixels));
        yield_if_due().await;
    }
    Ok(())
}

/// The part of the file the decoder has been given and hasn't used yet.
struct Feed<'a> {
    file: &'a [u8],
    start: usize,
    end: usize,
}

impl Feed<'_> {
    /// Decodes up to the next event, giving the decoder more of the file if it's out of it.
    fn process(&mut self, decoder: &mut JxlDecoder, output: Option<JxlOutputBuffer<'_>>) -> Result<Event, ImageError> {
        let mut unused = &self.file[self.start..self.end];
        let mut output = output.map(|output| [output]);
        let event = decoder
            .process(&mut unused, output.as_mut().map(<[_; 1]>::as_mut_slice), None)
            .map_err(|error| image_error(&error))?;
        self.start = self.end - unused.len();

        if matches!(event, Event::NeedMoreInput { .. }) {
            if self.end == self.file.len() {
                return Err(ImageError::malformed("it ends before its pixels do"));
            }
            self.end = self.file.len().min(self.end + FEED_BYTES);
        }
        Ok(event)
    }
}

/// Returns the type of sample to ask for, which holds all of the file's precision.
fn samples(header: &ImageHeaderInfo) -> (Samples, JxlDataFormat) {
    let pixels = header.pixels();
    match (pixels.sample_type, pixels.bits_per_channel) {
        (SampleType::Uint, ..=8) => (Samples::U8, JxlDataFormat::U8 { bit_depth: 8 }),
        (SampleType::Uint, ..=16) => {
            (Samples::U16Le, JxlDataFormat::U16 { endianness: Endianness::LittleEndian, bit_depth: 16 })
        }
        _ => (Samples::F32Le, JxlDataFormat::F32 { endianness: Endianness::LittleEndian }),
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;

    use geeb_core_files::poll_once;

    use super::*;
    use crate::{
        load::{TexMapR, TexMapRgba},
        probe::Orientation,
    };

    // Lossless files from `cjxl`, since nothing here can write them.

    /// 3 by 2 RGB pixels of 10x + y, 100 + x and 200 + y.
    const RGB8: &[u8] =
        b"\xff\x0a\x08\x40\x10\x09\x08\x00\x01\x00\x74\x00\x4b\x18\x8b\x15\xc2\x01\x78\x93\x8b\x75\x81\x30\
        \x00\x84\x0a\x2a\x78\xe4\xe0\x34\x2a\x7c\xe4\x65\xc8\x86\x42\x90\x00";

    /// 3 by 2 pixels of grey, 50x + y, and alpha, 255 - x - y.
    const GREY_ALPHA8: &[u8] =
        b"\xff\x0a\x08\x40\xb0\x28\x6e\x04\x08\x00\x10\x00\x8c\x00\x4b\x18\x8b\x15\x52\x5c\xd3\x6d\xec\
        \x79\x1c\xbf\x11\x0e\x09\x1a\xd9\x05\x0e\x00\x14\x00\x8a\xb2\xe1\x51\x12\x1d\xf3\x25\xe3\xcf\x77\xbe\x02";

    /// 2 grey pixels of 16 bits: 0x8000 and 0xFFFF. It and the next say they need the format's higher limits.
    const GREY16: &[u8] = b"\x00\x00\x00\x0c\x4a\x58\x4c\x20\x0d\x0a\x87\x0a\x00\x00\x00\x14\x66\x74\x79\x70\x6a\x78\x6c\
        \x20\x00\x00\x00\x00\x6a\x78\x6c\x20\x00\x00\x00\x09\x6a\x78\x6c\x6c\x0a\x00\x00\x00\x23\x6a\x78\x6c\x63\xff\x0a\
        \x00\x70\xfc\x00\xc5\x8d\x08\x00\x01\x00\x34\x00\x4b\x18\x8b\x15\x42\x8a\x82\x71\x02\x00\xf0\xff\x03";

    /// 2 RGB pixels of 32-bit floats: 0.5, -2 and 1000, then 0, 0.25 and 1.
    const RGB32F: &[u8] = b"\x00\x00\x00\x0c\x4a\x58\x4c\x20\x0d\x0a\x87\x0a\x00\x00\x00\x14\x66\x74\x79\x70\x6a\x78\x6c\
        \x20\x00\x00\x00\x00\x6a\x78\x6c\x20\x00\x00\x00\x09\x6a\x78\x6c\x6c\x0a\x00\x00\x00\x37\x6a\x78\x6c\x63\xff\x0a\
        \x00\x70\x72\x00\xc5\x85\x08\x00\x01\x00\x84\x00\x4b\x18\x8b\x15\xc2\x02\xf9\x71\xe0\x00\x00\x00\xf0\xfd\xff\x5f\
        \xf6\xfe\xff\xff\xff\x01\x00\x00\xfa\x03\x00\xd0\x23\xfa\xff\x9f\x0f";

    /// Decodes a flat, upright file.
    fn decoded(file: &[u8], format: Format) -> Result<Vec<u8>, ImageError> {
        let header = ImageHeaderInfo::probe(file)?;
        let size = [header.width, header.height];
        let mut texture = vec![0; (size[0] * size[1] * format.pixel_bytes()) as usize];
        let placement = Placement::new(Orientation::Upright, size, size, 1, format.pixel_bytes());
        {
            let mut decode = pin!(decode(&mut texture, file, format, &header, placement, 0));
            // It yields whenever its time is up.
            loop {
                if let Some(result) = poll_once(decode.as_mut()) {
                    break result?;
                }
            }
        }
        Ok(texture)
    }

    #[test]
    fn eight_bit_images_decode_with_their_channels() {
        let rgba8 = Format::Rgba8Unorm(TexMapRgba::RGBA);
        let pixels = |pixel: fn(u8, u8) -> [u8; 4]| -> Vec<u8> {
            (0..2).flat_map(|y| (0..3).flat_map(move |x| pixel(x, y))).collect()
        };
        assert_eq!(
            decoded(RGB8, rgba8).expect("the file is valid"),
            pixels(|x, y| [10 * x + y, 100 + x, 200 + y, 255])
        );
        let grey = pixels(|x, y| [50 * x + y, 50 * x + y, 50 * x + y, 255 - x - y]);
        assert_eq!(decoded(GREY_ALPHA8, rgba8).expect("the file is valid"), grey);
    }

    #[test]
    fn deeper_images_keep_their_precision() {
        let floats = |bytes: Vec<u8>| -> Vec<f32> {
            bytes.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
        };
        let grey = decoded(GREY16, Format::R32Float(TexMapR::R)).expect("the file is valid");
        assert_eq!(floats(grey), [32768.0 / 65535.0, 1.0]);
        let rgb = decoded(RGB32F, Format::Rgba32Float(TexMapRgba::RGBA)).expect("the file is valid");
        assert_eq!(floats(rgb), [0.5, -2.0, 1000.0, 1.0, 0.0, 0.25, 1.0, 1.0]);
    }

    #[test]
    fn deep_integers_are_not_asked_for_as_floats() {
        // The decoder can give floats in another transfer function than it gives integers.
        let header = ImageHeaderInfo::probe(GREY16).expect("the file is valid");
        assert!(matches!(samples(&header), (Samples::U16Le, JxlDataFormat::U16 { bit_depth: 16, .. })));
    }

    #[test]
    fn a_file_larger_than_one_feed_decodes_the_same() {
        // A container whose first box is padding.
        let container_box = |name: &[u8], data: &[u8]| [&(data.len() as u32 + 8).to_be_bytes(), name, data].concat();
        let file = [
            container_box(b"JXL ", b"\x0d\x0a\x87\x0a"),
            container_box(b"ftyp", b"jxl \0\0\0\0jxl "),
            container_box(b"free", &[0; FEED_BYTES * 2]),
            container_box(b"jxlc", RGB8),
        ]
        .concat();
        let format = Format::Rgba8Unorm(TexMapRgba::RGBA);
        assert_eq!(
            decoded(&file, format).expect("the file is valid"),
            decoded(RGB8, format).expect("the file is valid")
        );
    }

    #[test]
    fn a_file_that_ends_early_is_an_error() {
        let result = decoded(&RGB8[..RGB8.len() - 8], Format::Rgba8Unorm(TexMapRgba::RGBA));
        assert!(matches!(result, Err(ImageError::Malformed(_))));
    }
}
