//! Tests for the surface configuration's pure parts, in `config`:
//! [`select_format`], with format lists shaped like the ones each platform
//! reports, [`aspect_clamp_max_dim`], and [`create_surface_configuration`],
//! which combines them. Configuring a real surface needs a device and a window, so
//! the diagnostic cart's runs cover that.
//!
//! An sRGB format anywhere in the list beats every plain one, whatever the
//! order. Within each level, the surface's own order decides, not the order
//! of `select_format`'s table.

use wgpu::TextureFormat;

use crate::{
    PresentSettings, SurfaceConfigurationError,
    present::{PresentEncoding, PresentTarget},
};

use super::config::*;

use TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm, Rgba8Unorm, Rgba8UnormSrgb, Rgba16Float};

/// GEEB's conservative `max_texture_dimension_2d`.
const LIMIT: u64 = 8192;

/// Vulkan on desktop usually lists the plain format before its sRGB twin.
/// The sRGB format still wins, so the hardware encodes.
#[test]
fn native_prefers_hardware_srgb() {
    let formats = [Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm];
    assert_eq!(select_format(&formats).ok(), Some((Bgra8UnormSrgb, PresentEncoding::HardwareSrgb)));
}

/// Canvases offer no sRGB formats, so the shader encodes. wgpu 30.0.2 lists
/// the browser's preferred format first, then the other 8-bit one, then
/// `Rgba16Float` where Chrome supports it, which SDR must not pick. Both
/// orders are checked.
#[test]
fn web_uses_shader_encoding_in_preferred_order() {
    let bgra_preferred = [Bgra8Unorm, Rgba8Unorm, Rgba16Float];
    assert_eq!(select_format(&bgra_preferred).ok(), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));

    let rgba_preferred = [Rgba8Unorm, Bgra8Unorm];
    assert_eq!(select_format(&rgba_preferred).ok(), Some((Rgba8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// Android's Vulkan surfaces use RGBA channel order, with an sRGB twin.
#[test]
fn android_prefers_hardware_srgb() {
    let formats = [Rgba8Unorm, Rgba8UnormSrgb, Rgb10a2Unorm];
    assert_eq!(select_format(&formats).ok(), Some((Rgba8UnormSrgb, PresentEncoding::HardwareSrgb)));
}

/// With both channel orders in one level, whichever the surface lists first
/// wins, in either order.
#[test]
fn surface_order_decides_within_a_level() {
    let rgba_first = [Rgba8UnormSrgb, Bgra8UnormSrgb];
    assert_eq!(select_format(&rgba_first).ok(), Some((Rgba8UnormSrgb, PresentEncoding::HardwareSrgb)));

    let bgra_first = [Bgra8UnormSrgb, Rgba8UnormSrgb];
    assert_eq!(select_format(&bgra_first).ok(), Some((Bgra8UnormSrgb, PresentEncoding::HardwareSrgb)));

    let plain_bgra_first = [Bgra8Unorm, Rgba8Unorm];
    assert_eq!(select_format(&plain_bgra_first).ok(), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// A wider format listed first is skipped: SDR only ever picks an 8-bit one.
#[test]
fn skips_leading_wide_formats() {
    let formats = [Rgba16Float, Rgb10a2Unorm, Bgra8Unorm];
    assert_eq!(select_format(&formats).ok(), Some((Bgra8Unorm, PresentEncoding::SoftwareSrgb)));
}

/// Without any 8-bit format there's nothing to pick.
#[test]
fn no_8bit_format() {
    assert!(matches!(select_format(&[Rgba16Float, Rgb10a2Unorm]), Err(SurfaceConfigurationError::NoValidConfig)));
    assert!(matches!(select_format(&[]), Err(SurfaceConfigurationError::NoValidConfig)));
}

/// A size within the limit passes through unchanged, including one whose
/// longer axis sits exactly on it.
#[test]
fn clamp_leaves_sizes_within_the_limit() {
    assert_eq!(aspect_clamp_max_dim(LIMIT, 1920, 1080), (1920, 1080));
    assert_eq!(aspect_clamp_max_dim(LIMIT, LIMIT, 4608), (LIMIT as u32, 4608));
    assert_eq!(aspect_clamp_max_dim(LIMIT, LIMIT, LIMIT), (LIMIT as u32, LIMIT as u32));
    assert_eq!(aspect_clamp_max_dim(LIMIT, 1, 1), (1, 1));
}

/// Over the limit, both axes scale by the same factor, so the longer axis
/// lands exactly on the limit and the aspect ratio holds, in either
/// orientation.
#[test]
fn clamp_scales_both_axes_together() {
    assert_eq!(aspect_clamp_max_dim(LIMIT, 9600, 5400), (8192, 4608));
    assert_eq!(aspect_clamp_max_dim(LIMIT, 5400, 9600), (4608, 8192));
    assert_eq!(aspect_clamp_max_dim(LIMIT, 11520, 2160), (8192, 1536));
}

/// The shorter axis is floored, never rounded up: 100 × 8192 / 9600 is
/// 85.3.
#[test]
fn clamp_floors_the_shorter_axis() {
    assert_eq!(aspect_clamp_max_dim(LIMIT, 9600, 100), (8192, 85));
    assert_eq!(aspect_clamp_max_dim(LIMIT, 100, 9600), (85, 8192));
}

/// An axis that would floor to zero stays at one, because a zero-sized
/// surface fails configuration.
#[test]
fn clamp_keeps_at_least_one_pixel() {
    assert_eq!(aspect_clamp_max_dim(LIMIT, 100_000, 1), (8192, 1));
    assert_eq!(aspect_clamp_max_dim(LIMIT, 1, 100_000), (1, 8192));
}

/// The largest sizes a `u32` can hold clamp without overflowing: the
/// multiply happens in `u64`, where `u32::MAX × 8192` fits.
#[test]
fn clamp_handles_the_largest_sizes() {
    let max = u64::from(u32::MAX);
    assert_eq!(aspect_clamp_max_dim(LIMIT, max, max), (8192, 8192));
    assert_eq!(aspect_clamp_max_dim(LIMIT, max, 1), (8192, 1));
}

/// For every 16:9 width from just over the limit to twice it, the longer
/// axis lands exactly on the limit, the shorter one is never past it, and
/// the aspect ratio is kept to within the one pixel the floor can cost.
#[test]
fn clamp_puts_the_longer_axis_on_the_limit() {
    for width in LIMIT + 1..=LIMIT * 2 {
        let height = width * 9 / 16;
        let (w, h) = aspect_clamp_max_dim(LIMIT, width, height);
        assert_eq!(u64::from(w), LIMIT, "{width}×{height}");

        // The exact clamped height is height × LIMIT / width, so the floored
        // one is at most one below it.
        let exact = height * LIMIT;
        assert!(u64::from(h) * width <= exact && exact < (u64::from(h) + 1) * width, "{width}×{height} gave {w}×{h}");
    }
}

/// The configuration takes the format and encoding from `select_format`,
/// the size as given, and GEEB's fixed choices for everything else.
#[test]
fn configuration_within_the_limit() {
    let (config, target) = create_surface_configuration(
        &[Bgra8Unorm, Bgra8UnormSrgb],
        LIMIT as u32,
        1920,
        1080,
        &PresentSettings::default(),
    )
    .expect("an sRGB format is offered");

    assert_eq!(
        config,
        wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: Bgra8UnormSrgb,
            width: 1920,
            height: 1080,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
            color_space: wgpu::SurfaceColorSpace::Srgb,
        }
    );
    assert_eq!(target, PresentTarget { format: Bgra8UnormSrgb, encoding: PresentEncoding::HardwareSrgb });
}

/// The configuration's size is the clamped one, so the surface is never
/// configured past the device's limit.
#[test]
fn configuration_is_clamped() {
    let (config, _) =
        create_surface_configuration(&[Rgba8Unorm], LIMIT as u32, 9600, 5400, &PresentSettings::default())
            .expect("a plain format is offered");
    assert_eq!((config.width, config.height), (8192, 4608));
}

/// Without any 8-bit format, there's no configuration.
#[test]
fn configuration_needs_an_8bit_format() {
    let result = create_surface_configuration(&[Rgba16Float], LIMIT as u32, 1920, 1080, &PresentSettings::default());
    assert!(matches!(result, Err(SurfaceConfigurationError::NoValidConfig)));
}

/// Builds a configuration that differs from the default only in the
/// requested frame latency, and returns the latency it was configured with.
fn configured_latency(requested: u32) -> u32 {
    let settings = PresentSettings { maximum_frame_latency: requested };
    let (config, _) = create_surface_configuration(&[Bgra8UnormSrgb], LIMIT as u32, 1920, 1080, &settings)
        .expect("an sRGB format is offered");
    config.desired_maximum_frame_latency
}

/// The frame latency comes from the settings, so a cart's choice reaches the
/// surface.
#[test]
fn configuration_takes_the_frame_latency() {
    assert_eq!(configured_latency(1), 1);
    assert_eq!(configured_latency(2), 2);
}

/// A latency outside 1 and 2 is clamped to the nearer of them.
#[test]
fn frame_latency_is_clamped() {
    assert_eq!(configured_latency(0), 1);
    assert_eq!(configured_latency(3), 2);
    assert_eq!(configured_latency(u32::MAX), 2);
}

/// `Presentation::resize` skips the reconfigure when the rebuilt
/// configuration equals the current one, so equality has to follow what the
/// surface would actually be configured with: two window sizes that clamp
/// to the same surface size compare equal, and a different size or format
/// doesn't.
#[test]
fn configurations_compare_by_what_is_configured() {
    let build = |formats: &[TextureFormat], width, height| {
        create_surface_configuration(formats, LIMIT as u32, width, height, &PresentSettings::default())
            .expect("an 8-bit format is offered")
            .0
    };

    // Both clamp to 8192×4608.
    assert_eq!(build(&[Bgra8UnormSrgb], 9600, 5400), build(&[Bgra8UnormSrgb], 9601, 5401));
    assert_ne!(build(&[Bgra8UnormSrgb], 1920, 1080), build(&[Bgra8UnormSrgb], 1920, 1081));
    assert_ne!(build(&[Bgra8UnormSrgb], 1920, 1080), build(&[Rgba8UnormSrgb], 1920, 1080));
}
