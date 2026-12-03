//! What a surface is configured with: the format, who encodes, the size
//! clamp and the fixed settings. When the surface offers nothing that fits,
//! the result is a [`SurfaceConfigurationError`].
//!
//! Everything here is pure, so it's tested in `surface/tests.rs` without a
//! device. The surface objects in the parent module call
//! [`create_surface_configuration`] and apply the result.

use wgpu::TextureFormat;

use crate::{PresentSettings, SurfaceConfigurationError, present::{PresentEncoding, PresentTarget}, settings::clamp_maximum_frame_latency_to_guaranteed_range};

/// Builds the surface configuration, and the present target that goes with
/// it, from the formats the surface offers, the device's
/// `max_texture_dimension_2d` and the requested size in physical pixels.
///
/// This is the one place a configuration is built: the first configure
/// and every resize call it. The format and encoding come from
/// [`select_format`], and the size is clamped by [`aspect_clamp_max_dim`].
/// The maximum frame latency comes from the settings, clamped to 1 or 2.
/// The rest is fixed: Fifo, the sRGB colour space, no extra view formats,
/// and the alpha mode chosen by wgpu (opaque where the surface supports it).
///
/// It's pure, so it's tested without a device. Configurations built from the
/// same inputs compare equal, which is how a resize tells whether anything
/// changed.
///
/// # Errors
///
/// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
/// offers no 8-bit RGBA or BGRA format.
pub(super) fn create_surface_configuration(
    formats: &[TextureFormat],
    dim_limit: u32,
    width: u32,
    height: u32,
    settings: &PresentSettings,
) -> Result<(wgpu::SurfaceConfiguration, PresentTarget), SurfaceConfigurationError> {

    let Ok((format, encoding)) = select_format(formats) else {
        return Err(SurfaceConfigurationError::NoValidConfig);
    };

    let requested = (width, height);
    let (width, height) = aspect_clamp_max_dim(dim_limit as u64, width as u64, height as u64);
    if (width, height) != requested {
        log::debug!(
            "surface size {}x{} clamped to {width}x{height} by max_texture_dimension_2d {dim_limit}",
            requested.0,
            requested.1,
        );
    }
    Ok((
        wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: clamp_maximum_frame_latency_to_guaranteed_range(settings.maximum_frame_latency),
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
            color_space: wgpu::SurfaceColorSpace::Srgb,
        },
        PresentTarget{ format, encoding }
    ))

}

/// Scales `width` × `height` down so neither axis exceeds `dim_limit`,
/// keeping the aspect ratio.
///
/// A size within the limit is returned unchanged. Otherwise both axes are
/// scaled by `dim_limit / max(width, height)` and floored, so the longer axis
/// lands exactly on the limit and the shorter one loses at most a pixel.
/// Both axes are scaled together rather than clamped separately, because on
/// web the browser stretches the backing store to the canvas, so an uneven
/// clamp would distort the image. Native compositors measured so far show
/// the smaller buffer unscaled, so there it only shrinks the image.
///
/// Every result is at least 1 on each axis, because a zero-sized surface
/// fails configuration. The arithmetic is in `u64`, so no `u32` size can
/// overflow it.
pub(super) fn aspect_clamp_max_dim(
    dim_limit: u64,
    width: u64,
    height: u64,
) -> (u32, u32) {
    let longest = u64::max(width, height);
    if longest <= dim_limit {
        (
            width.max(1) as u32,
            height.max(1) as u32
        )
    } else {
        (
           ((width  * dim_limit)/longest.max(1)).max(1) as u32,
           ((height * dim_limit)/longest.max(1)).max(1) as u32,
        )
    }
}

/// Chooses the SDR surface format from the formats the surface offers, and
/// who encodes for it.
///
/// An 8-bit `*Srgb` format beats every plain unorm one, wherever it sits in
/// the list, because the hardware then encodes. Within each of those two
/// levels, the surface's own order decides between RGBA and BGRA, so the
/// platform's preferred format wins (on web, the browser's preferred canvas
/// format is listed first). Wider formats, such as `Rgba16Float`, are never
/// chosen here.
///
/// # Errors
///
/// Returns [`SurfaceConfigurationError::NoValidConfig`] if the surface
/// offers no 8-bit RGBA or BGRA format.
pub(super) fn select_format(
    formats: &[TextureFormat],
) -> Result<(TextureFormat, PresentEncoding), SurfaceConfigurationError> {
    const SDR_DESIRED: [(&[wgpu::TextureFormat], PresentEncoding); 2] = [
        (&[wgpu::TextureFormat::Rgba8UnormSrgb, wgpu::TextureFormat::Bgra8UnormSrgb], PresentEncoding::HardwareSrgb),
        (&[wgpu::TextureFormat::Rgba8Unorm,     wgpu::TextureFormat::Bgra8Unorm    ], PresentEncoding::SoftwareSrgb),
    ];

    for (level, encoding) in SDR_DESIRED {
        let mut selected = None;
        for t_format in level {
            if let Some((m_idx, m_format)) = formats.iter()
                .enumerate()
                .find(|(_, m_format)| t_format == *m_format)
            {
                if let Some((s_idx, _)) = selected {
                    if m_idx < s_idx {
                        selected = Some((m_idx, m_format));
                    }
                } else {
                    selected = Some((m_idx, m_format));
                }
            }
        }
        if let Some((_, s_format)) = selected {
            return Ok((*s_format, encoding));
        }
    }

    Err(SurfaceConfigurationError::NoValidConfig)

}
