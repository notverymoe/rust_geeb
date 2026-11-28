//! Tests for [`calculate_viewport`], against the fixed 640×360 framebuffer.
//!
//! The viewport is always on whole pixels and always inside the surface. With
//! integer scaling, any surface at least 640×360 gets the largest whole scale
//! that fits, centred, with the remainder split as evenly as whole pixels
//! allow. A smaller surface takes the fractional fallback, which fills the
//! limiting axis exactly.
//!
//! A zero size never reaches the present (the surface stays unconfigured), so
//! the smallest surface tested is 1×1.

use super::*;

/// The viewport for a `width`×`height` surface, with integer scaling on, as
/// `(x, y, width, height)`.
fn layout(width: f32, height: f32) -> (f32, f32, f32, f32) {
    calculate_viewport(width, height, 640.0, 360.0, true)
}

/// Exact multiples of 640×360, from 1× to 6×, fill the surface with no
/// letterbox.
#[test]
fn exact_multiples_fill_the_surface() {
    for (width, height) in [(640.0, 360.0), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
        assert_eq!(layout(width, height), (0.0, 0.0, width, height), "{width}×{height}");
    }
}

/// Desktop scaling at 125% and 150% on a 1920×1080 logical desktop.
/// The physical sizes fall between multiples, so they round down to
/// 3× and 4×.
#[test]
fn fractional_scale_factors() {
    assert_eq!(layout(2400.0, 1350.0), (240.0, 135.0, 1920.0, 1080.0));
    assert_eq!(layout(2880.0, 1620.0), (160.0, 90.0, 2560.0, 1440.0));
}

/// A surface with a different aspect ratio letterboxes only the axis with
/// room to spare: 16:10 gets bars top and bottom, ultrawide at the sides.
#[test]
fn remainder_on_one_axis() {
    assert_eq!(layout(1920.0, 1200.0), (0.0, 60.0, 1920.0, 1080.0));
    assert_eq!(layout(3440.0, 1440.0), (440.0, 0.0, 2560.0, 1440.0));
}

/// An odd remainder can't split evenly, so the offset rounds down and the
/// extra pixel goes to the right or bottom bar. A half-pixel offset would put
/// pixel centres on texel boundaries, and nearest sampling would draw uneven
/// texels.
#[test]
fn odd_remainders_stay_on_whole_pixels() {
    assert_eq!(layout(1921.0, 1081.0), (0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(layout(1923.0, 1083.0), (1.0, 1.0, 1920.0, 1080.0));
    assert_eq!(layout(1279.0, 719.0), (319.0, 179.0, 640.0, 360.0));
    // Just short of 2× on one axis drops both to 1×.
    assert_eq!(layout(1280.0, 719.0), (320.0, 179.0, 640.0, 360.0));
}

/// One pixel short of 640×360 on either axis takes the fallback. The limiting
/// axis is filled exactly; the other is rounded to whole pixels and centred.
#[test]
fn just_under_takes_the_fallback() {
    assert_eq!(layout(639.0, 360.0), (0.0, 0.0, 639.0, 359.0));
    assert_eq!(layout(640.0, 359.0), (1.0, 0.0, 638.0, 359.0));
    assert_eq!(layout(1.0, 1.0), (0.0, 0.0, 1.0, 1.0));
}

/// Every fallback size fills its limiting axis exactly, and stays inside the
/// surface. `scale * src` should equal the surface's size on that axis, but
/// `dst / src * src` can round to just below it in `f32`, so a floor there
/// would lose the last pixel, and centring on an unrounded size just above it
/// would give an offset of -1.
#[test]
fn fallback_fills_the_limiting_axis() {
    for width in (1..640_u16).map(f32::from) {
        let (x, y, w, h) = layout(width, 360.0);
        assert_eq!((x, w), (0.0, width), "{width}×360");
        assert!(y >= 0.0 && y + h <= 360.0, "{width}×360: y {y}, height {h}");
    }
    for height in (1..360_u16).map(f32::from) {
        let (x, y, w, h) = layout(640.0, height);
        assert_eq!((y, h), (0.0, height), "640×{height}");
        assert!(x >= 0.0 && x + w <= 640.0, "640×{height}: x {x}, width {w}");
    }
}

/// With integer scaling off, a surface larger than the framebuffer gets the
/// fractional scale instead of the next whole one down.
#[test]
fn fractional_upscale_when_integer_scaling_is_off() {
    assert_eq!(calculate_viewport(960.0, 540.0, 640.0, 360.0, false), (0.0, 0.0, 960.0, 540.0));
    assert_eq!(calculate_viewport(960.0, 540.0, 640.0, 360.0, true), (160.0, 90.0, 640.0, 360.0));
}
