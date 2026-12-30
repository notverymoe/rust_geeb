//! The level build: everything that depends only on the level, not on the
//! camera, so it runs once at load.
//!
//! 1. The scene's parts: brushes, movers, the enclosure, and the lights,
//!    the three that change added after the lamps at fixed indices, every
//!    one fitted to the scene's bounds.
//! 2. Surfaces: every brush face as a polygon, T-junctions closed, then
//!    triangles (`geometry`).
//! 3. The upload: surfaces, the GPU's brushes and room for its volumes, and
//!    the trash piles, each meshed.
//! 4. Which pairs of brush and light are still: neither moves. Jobs build
//!    each still pair's volume ([`StillBuild`]), which is kept, and they're
//!    uploaded together a few ticks later. Every other pair's is the GPU's,
//!    each frame.

use super::{DebugView, Shadows, VolumeTally, mover_mesh, scene_bounds};
use crate::geometry::hull::ConvexHull;
use crate::geometry::surface::{self, SurfaceMesh};
use crate::geometry::tjunction;
use crate::lights::PointLight;
use crate::lights::flashlight::Flashlight;
use crate::lights::lightning::Lightning;
use crate::lights::moving::MovingLight;
use crate::renderer::{Renderer, material};
use crate::scenes::{self, movers::Mover};
use crate::volumes::build::StillBuild;
use geeb::CartCtx;
use std::sync::Arc;

/// The trash piles' mesh grid, in metres.
pub(super) const PILE_CELL: f64 = 0.06;

impl Shadows {
    /// Builds the level, uploads it, and places the camera at the first
    /// viewpoint.
    pub(super) fn new(ctx: &CartCtx<'_>) -> Self {
        let scene = scenes::active();
        log::info!("shadows: {scene:?} scene");
        let mut brushes = scene.brushes();
        let statics = brushes.len();
        let movers = scene.movers(statics);
        let enclosure = scene.enclosure();
        let bounds = scene_bounds(brushes.iter().chain(&enclosure), &movers);
        let mut lights = scene.lights();
        let lightning = Lightning::new(lights.len());
        lights.push(lightning.light());
        let moving = MovingLight::new(lights.len());
        lights.push(moving.light());
        let (_, camera) = scene.viewpoints().swap_remove(0);
        let flashlight = Flashlight::new(lights.len());
        lights.push(flashlight.light(&camera));
        let lights: Vec<PointLight> = lights.into_iter().map(|light| light.fitted(bounds)).collect();

        // Surfaces to draw: every brush face, with other brushes' corners
        // inserted along its edges so seams between brushes cannot crack,
        // then triangulated with normals and UVs.
        let mut surfaces = surface::brush_faces(&brushes, |brush, normal| scene.layer(brush, normal));
        tjunction::insert_corners(&mut surfaces, &brushes);
        // The enclosure's slabs meet only each other, and it receives light
        // without casting, so it joins the surfaces and nothing else.
        let mut walls = surface::brush_faces(&enclosure, |brush, normal| scene.layer(brush, normal));
        tjunction::insert_corners(&mut walls, &enclosure);
        surfaces.extend(walls);
        let mesh = SurfaceMesh::new(&surfaces);

        // Movers join the brushes after that step: their edges slide past
        // their neighbours' corners, so there is nothing fixed to insert.
        brushes.extend(movers.iter().map(Mover::hull));
        let mover_meshes: Vec<SurfaceMesh> =
            movers.iter().map(|mover| mover_mesh(&brushes[mover.brush], mover.offset())).collect();

        // What moves: the movers' brushes, after the static ones, and the
        // moving light and the flashlight, last.
        let brush_moves: Vec<bool> = (0..brushes.len()).map(|brush| brush >= statics).collect();
        let light_moves: Vec<bool> =
            (0..lights.len()).map(|light| light == moving.index || light == flashlight.index).collect();

        log::info!(
            "shadows: {} brushes, {} surface triangles, {} lights",
            brushes.len(),
            mesh.triangles.len() / 3,
            lights.len(),
        );

        let mut renderer = Renderer::new(
            ctx.device(),
            ctx.queue(),
            &mesh,
            &mover_meshes,
            &brushes,
            &brush_moves,
            &light_moves,
            ctx.framebuffer().texture(),
        );

        // A still brush's volume for a still light depends only on the two,
        // not on the camera, so it's built once and kept, by a job. Every
        // other pair's is the GPU's, built each frame.
        let brushes: Vec<Arc<ConvexHull>> = brushes.into_iter().map(Arc::new).collect();
        let volumes = lights.iter().map(|_| brushes.iter().map(|_| None).collect()).collect();
        let still_lights = lights.iter().copied().enumerate().filter(|&(light, _)| !light_moves[light]).collect();
        let still_build = StillBuild::start(ctx, &brushes[..statics], still_lights);

        // The trash piles: each meshed, then written with its spheres.
        let mut piles = scene.piles();
        for (index, pile) in piles.iter_mut().enumerate() {
            let mesh = pile.mesh(PILE_CELL);
            renderer.write_pile(ctx.device(), ctx.queue(), index, pile, &mesh);
        }
        if !piles.is_empty() {
            log::info!(
                "shadows: {} trash piles, {} spheres",
                piles.len(),
                piles.iter().map(|pile| pile.spheres.len()).sum::<usize>(),
            );
        }

        Self {
            brushes,
            walls: enclosure,
            movers,
            piles,
            held: None,
            falling: Vec::new(),
            lights,
            bounds,
            volumes,
            still_build: Some(still_build),
            moving,
            paused: false,
            lightning,
            renderer,
            maps: Some(material::load(ctx)),
            camera,
            viewpoint: 0,
            flashlight,
            view: DebugView::Off,
            frame_time_logged: None,
            volume_tally: VolumeTally::default(),
            z_fail_count: 0,
            #[cfg(not(target_arch = "wasm32"))]
            capture: None,
            #[cfg(not(target_arch = "wasm32"))]
            bench: None,
        }
    }
}
