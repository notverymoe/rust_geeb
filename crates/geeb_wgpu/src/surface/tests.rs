//! Tests for [`select_format`], with format lists shaped like the ones each
//! platform reports.
//!
//! An sRGB format anywhere in the list beats every plain one, whatever the
//! order. Within each level, the surface's own order decides, not the order
//! of `select_format`'s table.

use super::*;

use TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm, Rgba8Unorm, Rgba8UnormSrgb, Rgba16Float};

/// Vulkan on desktop usually lists the plain format before its sRGB twin.
/// The sRGB format still wins, so the hardware encodes.
#[test]
fn native_prefers_hardware_srgb() {
    let formats = [Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm];
    assert_eq!(select_format(&formats), Some((Bgra8UnormSrgb, PresentEncoding::HardwareSrgb)));
}

/// Canvases offer no sRGB formats, so the shader encodes. wgpu 30.0.2 lists
/// the browser's preferred format first, then the other 8-bit one, then
/// `Rgba16Float` where Chrome supports it, which SDR must not pick. Desktop
/// browsers usually prefer BGRA and Android ones RGBA, so both orders are
/// checked.
#[test]
fn web_uses_shader_encoding_in_preferred_order() {
    let bgra_preferred = [Bgra8Unorm, Rgba8Unorm, Rgba16Float];
    assert_eq!(select_format(&bgra_preferred), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));

    let rgba_preferred = [Rgba8Unorm, Bgra8Unorm];
    assert_eq!(select_format(&rgba_preferred), Some((Rgba8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// Android's Vulkan surfaces use RGBA channel order, with an sRGB twin.
#[test]
fn android_prefers_hardware_srgb() {
    let formats = [Rgba8Unorm, Rgba8UnormSrgb, Rgb10a2Unorm];
    assert_eq!(select_format(&formats), Some((Rgba8UnormSrgb, PresentEncoding::HardwareSrgb)));
}

/// With both channel orders in one level, whichever the surface lists first
/// wins, in either order.
#[test]
fn surface_order_decides_within_a_level() {
    let rgba_first = [Rgba8UnormSrgb, Bgra8UnormSrgb];
    assert_eq!(select_format(&rgba_first), Some((Rgba8UnormSrgb, PresentEncoding::HardwareSrgb)));

    let bgra_first = [Bgra8UnormSrgb, Rgba8UnormSrgb];
    assert_eq!(select_format(&bgra_first), Some((Bgra8UnormSrgb, PresentEncoding::HardwareSrgb)));

    let plain_bgra_first = [Bgra8Unorm, Rgba8Unorm];
    assert_eq!(select_format(&plain_bgra_first), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// A wider format listed first is skipped: SDR only ever picks an 8-bit one.
#[test]
fn skips_leading_wide_formats() {
    let formats = [Rgba16Float, Rgb10a2Unorm, Bgra8Unorm];
    assert_eq!(select_format(&formats), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// Without any 8-bit format there's nothing to pick.
#[test]
fn no_8bit_format() {
    assert_eq!(select_format(&[Rgba16Float, Rgb10a2Unorm]), None);
    assert_eq!(select_format(&[]), None);
}
