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

#[test]
fn an_srgb_format_wins_then_the_surfaces_own_order() {
    use PresentEncoding::{HardwareSrgb, SoftwareSrgb};

    for (formats, expected) in [
        // Vulkan usually lists the plain format before its sRGB twin, as BGRA
        // on desktop and RGBA on Android. The hardware still encodes.
        ([Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm].as_slice(), (Bgra8UnormSrgb, HardwareSrgb)),
        (&[Rgba8Unorm, Rgba8UnormSrgb, Rgb10a2Unorm], (Rgba8UnormSrgb, HardwareSrgb)),
        // With both orders in one level, whichever comes first.
        (&[Rgba8UnormSrgb, Bgra8UnormSrgb], (Rgba8UnormSrgb, HardwareSrgb)),
        (&[Bgra8UnormSrgb, Rgba8UnormSrgb], (Bgra8UnormSrgb, HardwareSrgb)),
        // Canvases have no sRGB formats, so the shader encodes. The browser's
        // preferred one is first, and Chrome can add a wide one.
        (&[Bgra8Unorm, Rgba8Unorm, Rgba16Float], (Bgra8Unorm, SoftwareSrgb)),
        (&[Rgba8Unorm, Bgra8Unorm], (Rgba8Unorm, SoftwareSrgb)),
        // SDR only picks an 8-bit one, even if a wider one is first.
        (&[Rgba16Float, Rgb10a2Unorm, Bgra8Unorm], (Bgra8Unorm, SoftwareSrgb)),
    ] {
        assert_eq!(select_format(formats).ok(), Some(expected), "{formats:?}");
    }
}

/// Without any 8-bit format there's nothing to pick.
#[test]
fn no_8bit_format() {
    assert!(matches!(select_format(&[Rgba16Float, Rgb10a2Unorm]), Err(SurfaceConfigurationError::NoValidConfig)));
    assert!(matches!(select_format(&[]), Err(SurfaceConfigurationError::NoValidConfig)));
}

#[test]
fn clamp_scales_both_axes_to_put_the_longer_on_the_limit() {
    let max = u64::from(u32::MAX);
    for (size, clamped) in [
        // Within it, or exactly on it, nothing changes.
        ((1920, 1080), (1920, 1080)),
        ((LIMIT, 4608), (8192, 4608)),
        ((1, 1), (1, 1)),
        // Over it, the aspect ratio holds in either orientation.
        ((9600, 5400), (8192, 4608)),
        ((5400, 9600), (4608, 8192)),
        // The shorter axis is floored: 100 × 8192 / 9600 is 85.3.
        ((9600, 100), (8192, 85)),
        // But never to zero, which fails configuration.
        ((100_000, 1), (8192, 1)),
        ((1, 100_000), (1, 8192)),
        // The largest sizes don't overflow.
        ((max, max), (8192, 8192)),
        ((max, 1), (8192, 1)),
    ] {
        assert_eq!(aspect_clamp_max_dim(LIMIT, size.0, size.1), clamped, "{size:?}");
    }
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

/// Builds a configuration that differs from the default only in the
/// requested frame latency, and returns the latency it was configured with.
fn configured_latency(requested: u32) -> u32 {
    let settings = PresentSettings { maximum_frame_latency: requested };
    let (config, _) = create_surface_configuration(&[Bgra8UnormSrgb], LIMIT as u32, 1920, 1080, &settings)
        .expect("an sRGB format is offered");
    config.desired_maximum_frame_latency
}

/// The frame latency comes from the settings, clamped to 1 and 2.
#[test]
fn configuration_takes_the_frame_latency() {
    for (requested, configured) in [(0, 1), (1, 1), (2, 2), (3, 2), (u32::MAX, 2)] {
        assert_eq!(configured_latency(requested), configured, "{requested}");
    }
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
