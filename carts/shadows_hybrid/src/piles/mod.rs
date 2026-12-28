//! Trash piles: heaps of spheres the player can take apart and add to, which
//! cast shadows without shadow volumes.
//!
//! # Distance fields
//!
//! A *signed distance field* describes a shape by a function: at any point
//! in space, how far it is to the shape's surface, negative inside and
//! positive outside. The surface is where the function is zero. A sphere's
//! is the distance to its centre less its radius; more complex shapes are
//! built by combining simpler ones, the nearer of two by their minimum.
//!
//! Such a field makes a ray easy to follow without knowing the shape's
//! triangles. Standing at a point where the field reads `d`, nothing of the
//! shape is nearer than `d`, so the ray can step `d` forward safely. Step
//! again from there, and again: the steps shrink as the ray nears the
//! surface, and stop when the field is nearly zero, a hit, or when the ray
//! has run its length, a miss. That's *sphere tracing*, as each step is
//! the radius of a ball known to be empty. It needs the field never to
//! overstate the distance, or a step could jump through the surface.
//!
//! # Piles
//!
//! A pile is a sheet draped over its spheres ([`pile`]): a smooth, closed
//! surface with no overhangs, given by a distance field. Everything a pile
//! does reads that one field:
//!
//! - **Drawing:** surface nets turn the field into a triangle mesh
//!   ([`mesh`]), drawn into the G-buffer like any surface.
//! - **Shadows:** a stencil shadow volume needs a closed mesh's silhouette,
//!   which for a smooth heap is long and changes with every landing.
//!   Instead the light shader asks, per pixel, whether the segment to the
//!   light crosses a pile: it marches the field, baked into a 3D texture,
//!   stepping by the distance it reads (`renderer/piles.rs` and
//!   `renderer/deferred.wgsl`). The two kinds of shadow meet on every
//!   surface, as a pixel is lit only where both let the light through.
//! - **Picking and landing:** a ray along the view finds the surface by the
//!   same march on the CPU, and a falling ball ([`ball`]) moves by the
//!   field, so it stops on the surface the shadows and the mesh show.
//!
//! A pile changes only when a ball leaves or joins it: it's meshed again,
//! and its field baked again, once.

pub(crate) mod ball;
pub(crate) mod mesh;
pub(crate) mod pile;

pub(crate) use pile::Pile;
