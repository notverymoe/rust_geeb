//! Headers for the tests of code that only needs those.

use super::{ChannelOrder, Channels, Encoding, ImageHeaderInfo, ImageKind, Orientation, PixelEncoding, SampleType};

/// An 8-bit RGBA PNG of one pixel.
pub(crate) const IMAGE: ImageHeaderInfo = ImageHeaderInfo {
    kind: ImageKind::Png,
    width: 1,
    height: 1,
    depth: 1,
    orientation: Orientation::Upright,
    channels: Channels::Rgba,
    encoding: Encoding::Pixels(PixelEncoding {
        bits_per_channel: 8,
        sample_type: SampleType::Uint,
        channel_order: ChannelOrder::Rgb,
    }),
    transfer_function: None,
    is_premultiplied: false,
    is_animated: false,
    mip_levels: 1,
    mips_halve_depth: false,
    supercompression: None,
    transient_bytes: 16,
};
