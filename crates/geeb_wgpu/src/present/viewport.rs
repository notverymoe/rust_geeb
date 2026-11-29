//! Where the framebuffer goes on the surface: the integer-scaled letterbox,
//! or the bilinear fallback on a surface smaller than the framebuffer.
//!
//! Pure, so it's tested in `present/tests.rs` without a device.

/// Places the framebuffer on the surface: returns the viewport as
/// `(x, y, width, height)` in surface pixels, for a `dst_w` × `dst_h`
/// surface and a `src_w` × `src_h` framebuffer (D9).
///
/// The scale is the largest that fits both axes. With `integer_scale`, a
/// scale above 1 is floored to a whole number, so every texel covers the same
/// number of pixels. Below 1, the fractional scale is kept: that's the
/// bilinear fallback, which the present's sampler filters.
///
/// The image size is rounded to whole pixels before it's centred, so the
/// fallback fills its limiting axis exactly (dividing and multiplying back in
/// `f32` can land just below the surface's size). The offsets are floored,
/// so an odd remainder puts the extra pixel in the right or bottom bar,
/// rather than putting pixel centres on texel boundaries. The image is at
/// least 1×1, and always inside the surface.
pub(super) fn calculate_viewport(
    dst_w: f32,
    dst_h: f32,
    src_w: f32,
    src_h: f32,
    integer_scale: bool,
) -> (f32, f32, f32, f32) {
    let mut scale = f32::min(dst_w/src_w, dst_h/src_h);
    if integer_scale && scale > 1.0 {
        scale = scale.floor();
    }
    let vp_w = (scale * src_w).round().max(1.0);
    let vp_h = (scale * src_h).round().max(1.0);
    (
        ((dst_w - vp_w) / 2.0).floor(),
        ((dst_h - vp_h) / 2.0).floor(),
        vp_w,
        vp_h,
    )
}
