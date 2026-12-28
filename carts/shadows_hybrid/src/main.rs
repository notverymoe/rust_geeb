//! Hybrid shadows: stencil shadow volumes for convex brushes with deferred
//! shading, each volume built where it's cheapest, and trash piles that
//! cast by marching a distance field instead.
//!
//! # The design
//!
//! A point light's shadow from a convex brush is a closed volume. Counting,
//! per pixel, how many volumes the ray from the eye enters and leaves
//! before reaching the surface tells whether the surface is in shadow:
//! that's the stencil shadow volume algorithm, and the `shadows` cart
//! teaches it from scratch. This cart builds on it in four ways:
//!
//! 1. **Still volumes are built once.** A still brush's volume for a still
//!    light never changes, so the CPU builds it at load, clipped to the
//!    light's box, and keeps it (`volumes::still`).
//! 2. **Moving volumes are built on the GPU.** Everything else, every
//!    mover's volume for every light and every brush's for a moving light,
//!    is extruded by a compute shader each frame (`volumes::extrude`), so
//!    moving costs the CPU nothing but a write of the light or the mover.
//!    Both kinds count into the same stencil.
//! 3. **Shading is deferred.** Surfaces are drawn once, into a G-buffer,
//!    and each light is shaded from it under its own stencil count, through
//!    its box, adding up in a 4-byte BT.2020 target. Lights whose boxes
//!    are hidden behind the scene are skipped (`renderer`).
//! 4. **Trash piles cast without volumes.** A pile is a smooth heap the
//!    player takes apart and adds to; its shadow is found per pixel by
//!    marching its distance field, baked into a 3D texture, toward the
//!    light (`piles`).
//!
//! The cart's [README](readme) covers running it and what it measured,
//! its [guide] walks through the design in reading order, and
//! `docs/notes/shadow-volumes.md` holds the measurements that chose it.
//!
//! # New to this?
//!
//! Each idea the cart rests on is explained once, from the ground up, in
//! the module where it first matters:
//!
//! - **The GPU and wgpu:** buffers, textures, shaders, pipelines, bind
//!   groups, passes, and how a frame is recorded: [`renderer`].
//! - **The depth buffer,** projection, reversed Z and the near plane:
//!   [`camera`].
//! - **Brushes, planes and convex hulls:** [`geometry`] and
//!   [`geometry::hull`].
//! - **Stencil shadow volumes:** the stencil buffer, counting a volume
//!   in and out, z-pass and z-fail, caps and sides: [`volumes`].
//! - **Building a volume from planes:** [`volumes::still`].
//! - **Compute shaders:** workgroups, barriers, atomics, indirect draws
//!   and points at infinity: [`volumes::extrude`].
//! - **Deferred shading** and the G-buffer, linear light and colour
//!   spaces: [`renderer`] and `renderer::targets`.
//! - **Depth bias, stencil operations and blending:** `renderer::pipelines`.
//! - **Occlusion queries:** `renderer::occlusion`.
//! - **Normal maps, mipmaps and sRGB:** `renderer::material`.
//! - **Distance fields, smooth minimums and sphere tracing:** [`piles`]
//!   and [`piles::pile`].
//! - **3D textures and trilinear filtering:** `renderer::piles`.
//!
//! # The modules
//!
//! - [`cart`]: what GEEB calls: the level build, each tick, each frame.
//! - [`controls`] and [`settings`]: the buttons, logged at startup, and
//!   the environment variables.
//! - [`scenes`]: the room, the mall and the piles room.
//! - [`geometry`]: convex hulls, and the surfaces drawn from them.
//! - [`lights`]: point lights in boxes, and the three that change.
//! - [`volumes`]: the still and the moving shadow volumes.
//! - [`piles`]: the trash piles' field, mesh and falling balls.
//! - [`renderer`]: everything on the GPU, and the shaders.
//! - [`camera`]: the fly camera.
//! - `tools`: frame capture and benchmarking, natively.
//!
//! World space is right-handed and Z-up, as TrenchBroom's is, in metres.
//!
//! The cart requires two WebGPU features: `timestamp-query`, to time its
//! passes, and `rg11b10ufloat-renderable`, for the lights' accumulation.

#![forbid(unsafe_code)]

mod camera;
mod cart;
mod controls;
mod geometry;
mod lights;
mod piles;
mod renderer;
mod scenes;
mod settings;
#[cfg(not(target_arch = "wasm32"))]
mod tools;
mod volumes;

// The README and the guide, as pages of the generated docs. Documentation
// only: they don't exist in a build.
#[cfg(doc)]
#[doc = include_str!("../README.md")]
mod readme {}
#[cfg(doc)]
#[doc = include_str!("../guide.md")]
mod guide {}

geeb::geeb_main!(cart::Shadows, "moe", "notvery", "geeb-shadows-hybrid");
