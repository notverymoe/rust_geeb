//! Stencil shadow volumes for convex brushes, built where each kind is
//! cheapest.
//!
//! # Shadows as regions of space
//!
//! A point is in shadow from a light when something blocks the straight
//! line between them. A shadow volume answers that geometrically: for each
//! caster and light, build the region of space the caster shadows, then
//! ask, for every pixel on screen, whether its surface lies inside any
//! volume. The answer is exact to the pixel, with none of a shadow map's
//! blur or resolution.
//!
//! For a brush lit from a point, the volume is a closed solid in three
//! parts ([`Part`]):
//!
//! - **The front cap:** the brush's *lit faces*, those facing the light.
//! - **The sides:** one face along each *silhouette edge*, an edge between
//!   a lit and an unlit face, running away from the light. They're the
//!   outline of the brush as the light sees it, swept outward.
//! - **The back cap:** what closes the far end: the light's box for the
//!   still volumes, and far corners, at infinity where need be, for the
//!   moving ones.
//!
//! # Counting with the stencil buffer
//!
//! The *stencil buffer* is a small integer per pixel, beside the depth,
//! that draws can add to, take from, and test against. The inside test runs
//! on it, with no ray tracing:
//!
//! 1. Draw the scene, filling the depth buffer with the visible surface.
//! 2. Draw every volume's faces with the depth test on, writing no depth
//!    and no colour: each face that reaches a pixel adds one to the
//!    stencil there, or takes one away, by which way it faces (a triangle
//!    seen from its front, by its winding, or its back).
//! 3. Light only where the count is zero.
//!
//! Follow the ray from the eye to a pixel's surface. Where it enters a
//! volume it crosses a front face, and where it leaves, a back face. A
//! volume it passes straight through adds one and takes one away; a
//! volume holding the surface is entered but never left before the ray
//! stops, and adds one. So the count is how many volumes hold the
//! surface. Which faces are counted, those in front of the surface or
//! those behind it, is [`Counting`].
//!
//! The volumes must be closed, with no cracks between their faces, or a
//! ray slips in or out uncounted and a whole stretch of screen flips
//! between lit and shadowed. And volumes cover much of the screen, so
//! counting them, their *fill*, is most of what this cart's GPU time goes
//! on.
//!
//! # Two kinds of volume
//!
//! Volumes come two ways here, and a light's of both kinds count into the
//! same stencil:
//!
//! - **Still** ([`still`]): a still brush's volume for a still light,
//!   built on the CPU once at load, in jobs ([`build`]), as a convex hull
//!   clipped to the light's box, and kept. Clipping keeps its fill down, and it
//!   never changes. Each frame the CPU picks z-pass or z-fail for it.
//! - **Moving** ([`extrude`]): every mover's volume for every light, and
//!   every brush's for a moving light, extruded by a compute shader every
//!   frame. Moving costs the CPU only a write of the mover or the light.
//!   These aren't clipped to the light's box: their back caps stop just
//!   past it, but their sides spill out around it, so they cost more fill,
//!   though only for what moves. The shader picks z-pass or z-fail itself.

pub(crate) mod build;
pub(crate) mod extrude;
pub(crate) mod still;

/// How a batch of shadow volumes is counted into stencil.
///
/// - **Z-pass** counts volume faces in front of the visible surface, those
///   that pass the depth test: front faces add one, back faces take one
///   away. It's cheap, as the GPU drops hidden fragments early. But the
///   count only starts at zero if the eye starts outside every volume, and
///   only sees every entry if the near plane cuts no volume open; either
///   way it's off by one, and a whole region flips.
/// - **Z-fail**, "Carmack's reverse", counts the faces behind the surface,
///   those that fail the depth test, back faces adding. It follows the ray
///   from the surface out to infinity instead, where it's outside every
///   volume, so it's right wherever the eye is, as long as volumes are
///   closed and nothing behind the surface is clipped away: every volume
///   is closed, and the far plane is at infinity. It's dearer, as it
///   processes exactly the hidden fragments z-pass drops.
///
/// Both add into the same count, so each volume uses whichever it can:
/// z-fail only where it could touch the pyramid from the eye to the near
/// plane.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Counting {
    ZPass,
    ZFail,
}

/// Which faces of the volumes a draw holds. Front caps lie on their
/// casters' lit faces and get a depth bias of their own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Part {
    Caps,
    Sides,
}

impl Part {
    pub(crate) const ALL: [Self; 2] = [Self::Caps, Self::Sides];
}
