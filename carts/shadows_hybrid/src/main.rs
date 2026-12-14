//! Deferred shading with stencil shadow volumes for convex brushes, with a
//! fly camera: the design the shadow-volume measurements point to.
//!
//! What stays still is built once on the CPU: each still brush's shadow from
//! each still light is a closed convex hull clipped to the light's box, as
//! in the `shadows` cart, and kept for good. What moves is built on the GPU
//! every frame: every mover's volume for every light,
//! and every brush's for the moving light, extruded by a compute shader.
//! Both kinds of volume count into the same stencil. The surfaces are drawn
//! once, into a G-buffer, and each light is shaded from it under its own
//! stencil count, adding up in a 4-byte BT.2020 target where the device can
//! render one. This cart's README covers how the parts fit, and
//! `docs/notes/shadow-volumes.md` the measurements that chose them.
//!
//! Controls, in GEEB's default layout (keyboard and mouse, then pad):
//!
//! - Look: the mouse, or the right stick.
//! - Fly along the view and strafe: WASD, or the left stick.
//! - Sink and rise: Q and E, or the shoulders.
//! - Boost: Left Shift, or the left stick's click.
//! - Slow turning and flying, for a close look: hold the right mouse button
//!   or Z, or the left trigger.
//! - Speed up and down: 1 and 3, or the d-pad's up and down.
//! - Jump to the next or previous viewpoint: 2 and 4, or the d-pad's right
//!   and left.
//! - Toggle the edge overlay: F, or the top face button.
//! - Pause or restart the moving light and the movers: Space, or the
//!   bottom face button.
//! - Strike lightning: R, or the left face button.
//! - Cycle the debug views (off, volumes, stencil counts): C, or the right
//!   face button.
//! - Cycle the framebuffer sizings: Tab, or Select.
//! - Log the frame time every 2 seconds, or stop: backquote, or Start.
//! - Log the camera pose, for frame capture: V or the middle mouse button,
//!   or the right stick's click.
//! - Capture the framebuffer and the surface as PNGs: the left mouse
//!   button or X, or the right trigger. Natively they're saved as files, and on
//!   web they're downloaded.
//!
//! The moving light's box holds the whole scene, so every brush casts into
//! it, and a door and a lift (`movers.rs`) cast for every light whose box
//! they reach as they move: every one of those volumes is the GPU's, so
//! moving costs the CPU nothing but a write of the light or the mover.
//!
//! The frame:
//!
//! - Build the moving volumes: one compute dispatch.
//! - G-buffer pass: every surface once, laying down depth, albedo and the
//!   normal, and the ambient term into the frame.
//! - Per light, inside the screen rectangle its box covers, count its
//!   volumes into the stencil: its still ones, z-fail for those the
//!   camera's near plane might touch and z-pass for the rest, then its
//!   moving ones, which the compute pass sorted the same way. Then shade it
//!   where the count is zero.
//! - Add the lights' accumulation into the frame.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod bench;
mod camera;
#[cfg(not(target_arch = "wasm32"))]
mod capture;
mod hull;
mod lightning;
mod mall;
mod material;
mod movers;
mod moving;
mod renderer;
mod scene;
mod shadow;
mod surface;
mod texture;
mod tjunction;
mod volumes;

use camera::FlyCamera;
use geeb::{
    CaptureTarget, Cart, CartCtx, CartEvent, PreparedCart,
    config::{CartConfig, FramebufferSizing, WindowSettings},
    geeb_main,
    time::{Duration, Instant},
    wgpu,
};
use glam::{DVec3, Mat4, Vec2, Vec3};
use hull::ConvexHull;
use lightning::Lightning;
use movers::Mover;
use moving::MovingLight;
use renderer::Renderer;
use shadow::{PointLight, ShadowVolume, shadow_volume};
use surface::SurfaceMesh;
use volumes::Counting;

/// How often the frame time is logged, while that's on.
const FRAME_TIME_PERIOD: Duration = Duration::from_secs(2);

/// The framebuffer sizes the cart cycles through: GEEB's default, then the
/// window's size at increasing scales. It starts at [`START_SIZING`].
fn sizings() -> [FramebufferSizing; 5] {
    [
        FramebufferSizing::default(),
        FramebufferSizing::Window { render_scale: 0.5 },
        FramebufferSizing::Window { render_scale: 1.0 },
        FramebufferSizing::Window { render_scale: 1.5 },
        FramebufferSizing::Window { render_scale: 2.0 },
    ]
}

/// The index into [`sizings`] the cart starts at: the window's own size,
/// render scale 1, so the scene is drawn at the display's resolution.
const START_SIZING: usize = 2;

/// What the frame shows in place of, or over, the lit scene.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DebugView {
    /// The lit scene alone.
    Off,
    /// The shadow volumes over the lit scene, coloured by how each is
    /// counted.
    Volumes,
    /// Each light's stencil count as a heatmap, in place of its light.
    Counts,
}

impl DebugView {
    const fn next(self) -> Self {
        match self {
            Self::Off => Self::Volumes,
            Self::Volumes => Self::Counts,
            Self::Counts => Self::Off,
        }
    }
}

/// Still volumes' triangles drawn, summed over the frames since the last
/// frame-time log. Fill is what volumes really cost, and the GPU can't be
/// timed here (timestamp queries are an optional feature), but triangles
/// track the volumes' size and number. The moving volumes' counts stay on
/// the GPU.
#[derive(Default)]
struct VolumeTally {
    frames: u64,
    z_pass: u64,
    z_fail: u64,
}

/// The cart: the level, built once, and the camera flying through it.
struct Shadows {
    /// The static brushes, then the movers' brushes where they are now.
    brushes: Vec<ConvexHull>,
    movers: Vec<Mover>,
    /// The static lights, then the lightning, then the moving light, each
    /// fitted to `bounds` (`PointLight::fitted`).
    lights: Vec<PointLight>,
    /// The bounds of every brush, wherever it moves, as `(min, max)`.
    bounds: (DVec3, DVec3),
    /// Per light, per brush: the brush's still volume, built once, `None`
    /// where it casts nothing into the light's box or where either moves.
    volumes: Vec<Vec<Option<ShadowVolume>>>,
    moving: MovingLight,
    /// Whether the moving light and the movers are held still.
    paused: bool,
    lightning: Lightning,
    renderer: Renderer,
    camera: FlyCamera,
    /// Index into the scene's viewpoints of the last viewpoint jumped to.
    viewpoint: usize,
    /// Whether the edge overlay is drawn.
    edges: bool,
    view: DebugView,
    /// Index into [`sizings`] of the framebuffer sizing asked for last.
    sizing: usize,
    /// When the frame time was last logged, or `None` while it isn't.
    frame_time_logged: Option<Instant>,
    volume_tally: VolumeTally,
    /// How many volumes used z-fail in the last frame, across all lights,
    /// so changes can be logged.
    z_fail_count: usize,
    /// The frame capture in progress, which replaces the controls.
    #[cfg(not(target_arch = "wasm32"))]
    capture: Option<capture::Capture>,
    /// The benchmark in progress, which replaces the controls.
    #[cfg(not(target_arch = "wasm32"))]
    bench: Option<bench::Bench>,
}

impl Cart for Shadows {
    fn prepare() -> PreparedCart<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        let capture = capture::Settings::from_env();
        #[cfg(not(target_arch = "wasm32"))]
        let bench = bench::Settings::from_env();
        // Capture wins over benchmarking, with its own fixed size.
        #[cfg(not(target_arch = "wasm32"))]
        let framebuffer = match (&capture, &bench) {
            (Some(_), _) => capture::FRAMEBUFFER,
            (None, Some(bench)) => bench.framebuffer,
            (None, None) => sizings()[START_SIZING],
        };
        #[cfg(target_arch = "wasm32")]
        let framebuffer = sizings()[START_SIZING];

        let config = CartConfig {
            window: WindowSettings {
                title: "GEEB: hybrid shadows".to_owned(),
                fullscreen: false,
                ..WindowSettings::default()
            },
            framebuffer,
            ..CartConfig::default()
        };

        PreparedCart {
            init: Box::new(move |ctx| {
                #[cfg_attr(target_arch = "wasm32", expect(unused_mut, reason = "capture is native only"))]
                let mut cart = Self::new(ctx);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(settings) = capture {
                    cart.start_capture(ctx, &settings);
                } else if let Some(settings) = bench {
                    cart.bench = Some(bench::Bench::new(&settings, scene::active().viewpoints().len()));
                }
                Ok(cart)
            }),
            config,
            report: None,
        }
    }

    fn event(&mut self, ctx: &mut CartCtx<'_>, event: CartEvent) {
        match event {
            CartEvent::FramebufferReconfigured => {
                let texture = ctx.framebuffer().texture();
                log::info!("shadows: framebuffer now {}×{}", texture.width(), texture.height());
                self.renderer.reconfigure(ctx.device(), texture);
            }
            #[cfg(not(target_arch = "wasm32"))]
            CartEvent::CaptureFinished { .. } => {
                if let Some(capture) = &mut self.capture {
                    capture.finished();
                }
            }
            _ => {}
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(capture) = &mut self.capture {
            match capture.tick(viewpoint_name) {
                capture::Step::Jump(index) => {
                    let camera = scene::active()
                        .viewpoints()
                        .into_iter()
                        .nth(index)
                        .map(|(_, camera)| camera)
                        .or(capture.camera());
                    if let Some(camera) = camera {
                        self.camera.jump_to(camera);
                    }
                }
                capture::Step::Wait => {}
                capture::Step::Done => ctx.exit(),
            }
            return;
        }

        // Benchmarking: each viewpoint in turn, with the moving light and the
        // movers moving and the lightning dark, for steady frames.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bench) = &mut self.bench {
            match bench.tick(Instant::now(), viewpoint_name) {
                bench::Step::Jump(index) => {
                    if let Some((_, camera)) = scene::active().viewpoints().into_iter().nth(index) {
                        self.camera.jump_to(camera);
                    }
                }
                bench::Step::Wait => {}
                bench::Step::Done => ctx.exit(),
            }
            self.advance_motion(ctx.queue(), dt);
            return;
        }

        let Some(controller) = ctx.controller_for(0).copied() else {
            return;
        };
        self.camera.fly(&controller, dt.as_secs_f64());

        if controller.face.north.presses > 0 {
            self.edges = !self.edges;
        }

        let jumps = i64::from(controller.dir.east.presses) - i64::from(controller.dir.west.presses);
        if jumps != 0 {
            let mut viewpoints = scene::active().viewpoints();
            self.viewpoint = (self.viewpoint as i64 + jumps).rem_euclid(viewpoints.len() as i64) as usize;
            let (name, camera) = viewpoints.swap_remove(self.viewpoint);
            log::info!("shadows: viewpoint {}, {name}", self.viewpoint + 1);
            self.camera.jump_to(camera);
        }

        if controller.face.south.presses > 0 {
            self.paused = !self.paused;
            log::info!("shadows: motion {}", if self.paused { "paused" } else { "running" });
        }
        if !self.paused {
            self.advance_motion(ctx.queue(), dt);
        }

        if controller.face.west.presses > 0 {
            self.lightning.strike();
        }
        if self.lightning.advance(dt.as_secs_f64()) {
            self.lights[self.lightning.index] = self.lightning.light().fitted(self.bounds);
        }

        if controller.face.east.presses > 0 {
            self.view = self.view.next();
            log::info!("shadows: debug view {:?}", self.view);
        }

        // Both targets, so one press shows the framebuffer and what the
        // present makes of it. GEEB logs where each one went.
        if controller.r_trigger.state.presses > 0 {
            ctx.request_capture(CaptureTarget::Framebuffer, "framebuffer");
            ctx.request_capture(CaptureTarget::Surface, "surface");
        }

        if controller.menu.presses > 0 {
            let sizings = sizings();
            self.sizing = (self.sizing + 1) % sizings.len();
            log::info!("shadows: asking for framebuffer sizing {:?}", sizings[self.sizing]);
            ctx.request_framebuffer_sizing(sizings[self.sizing]);
        }

        if controller.pause.presses > 0 {
            self.frame_time_logged = match self.frame_time_logged {
                Some(_) => None,
                None => Some(Instant::now()),
            };
            let state = if self.frame_time_logged.is_some() { "on" } else { "off" };
            log::info!("shadows: frame time logging {state}");
            self.volume_tally = VolumeTally::default();
        }
        if let Some(logged) = self.frame_time_logged
            && logged.elapsed() >= FRAME_TIME_PERIOD
        {
            if let Some(average) = ctx.perf_mon().average_frame_time() {
                let ms = average.as_secs_f64() * 1e3;
                log::info!("shadows: {ms:.2} ms a frame on average, {:.0} fps", 1e3 / ms);
            }
            let tally = std::mem::take(&mut self.volume_tally);
            if let Some(frames) = std::num::NonZeroU64::new(tally.frames) {
                let per_frame = |triangles: u64| triangles / frames;
                log::info!(
                    "shadows: {} still volume triangles a frame, {} z-pass and {} z-fail",
                    per_frame(tally.z_pass + tally.z_fail),
                    per_frame(tally.z_pass),
                    per_frame(tally.z_fail),
                );
            }
            self.frame_time_logged = Some(Instant::now());
        }
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        let framebuffer = ctx.framebuffer();
        let size = framebuffer.texture().size();
        let aspect = f64::from(size.width) / f64::from(size.height);
        let view_proj = self.camera.view_proj(aspect);
        let near_pyramid = self.camera.near_pyramid(aspect);
        let near_bounds = near_pyramid.bounds();

        let queue = ctx.queue();
        let mut frame = self.renderer.begin_frame(queue, ctx.encoder(), framebuffer, view_proj, &self.lights);
        // The moving volumes, built for where the moving light, the movers
        // and the camera are now; the compute pass picks z-pass or z-fail for
        // each as the CPU does for the still ones below.
        frame.build_volumes(&self.lights, self.camera.eye, self.camera.near_corners(aspect));
        frame.gbuffer();

        let mut z_fail_count = 0;
        let mut debug_volumes = Vec::new();
        let tally = &mut self.volume_tally;
        tally.frames += 1;
        // The lights that can add anything, each with the screen rectangle
        // its box covers, and its volumes split by counting: not dark, as the
        // lightning is between flashes, and on screen.
        let mut shown = Vec::new();
        for (index, (light, volumes)) in self.lights.iter().zip(&self.volumes).enumerate() {
            if light.colour == Vec3::ZERO {
                continue;
            }
            let Some(scissor) = light_scissor(light, view_proj, size) else {
                continue;
            };

            // Z-pass counts volume faces in front of the visible surface,
            // which fails when the eye is inside a volume or the near plane
            // cuts one open. Any volume touching the near-plane pyramid
            // could be such a volume, so it uses z-fail, which counts faces
            // behind the surface instead. Both add into the same stencil
            // count.
            let mut z_fail = Vec::new();
            let mut z_pass = Vec::new();
            for (brush, volume) in volumes.iter().enumerate() {
                if let Some(volume) = volume {
                    let batch =
                        if touches(&volume.hull, &near_pyramid, near_bounds) { &mut z_fail } else { &mut z_pass };
                    batch.push(brush);
                }
            }
            z_fail_count += z_fail.len();
            shown.push((index, scissor, z_pass, z_fail));
        }

        for (index, scissor, z_pass, z_fail) in &shown {
            let (z_pass_triangles, z_fail_triangles) = frame.count_volumes(*index, *scissor, z_pass, z_fail);
            tally.z_pass += u64::from(z_pass_triangles);
            tally.z_fail += u64::from(z_fail_triangles);
            if self.view == DebugView::Counts {
                frame.show_count(*scissor);
            } else {
                frame.shade(*index, *scissor);
            }
        }

        // The debug views and the overlay draw over every light.
        frame.add_accumulation();
        if self.view == DebugView::Volumes {
            let lights: Vec<usize> = shown.iter().map(|&(index, ..)| index).collect();
            for (index, _, z_pass, z_fail) in shown {
                debug_volumes.push((index, z_pass, Counting::ZPass));
                debug_volumes.push((index, z_fail, Counting::ZFail));
            }
            frame.debug_volumes(&debug_volumes, &lights);
        }
        if self.edges {
            frame.edges();
        }

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(capture) = &mut self.capture {
            capture.draw(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bench) = &mut self.bench {
            bench.draw(Instant::now());
        }

        if z_fail_count != self.z_fail_count {
            log::debug!("shadows: {z_fail_count} volumes use z-fail");
            self.z_fail_count = z_fail_count;
        }
    }
}

impl Shadows {
    /// Builds the level, uploads it, and places the camera at the first
    /// viewpoint.
    fn new(ctx: &CartCtx<'_>) -> Self {
        let scene = scene::active();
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
        let lights: Vec<PointLight> = lights.into_iter().map(|light| light.fitted(bounds)).collect();

        // Level build: everything below depends only on the level, not on
        // the camera, so it runs once at load.

        // Surfaces to draw: every brush face, with other brushes' corners
        // inserted along its edges so seams between brushes cannot crack,
        // then triangulated with normals and UVs.
        let mut surfaces = surface::brush_faces(&brushes);
        tjunction::insert_corners(&mut surfaces, &brushes);
        // The enclosure's slabs meet only each other, and it receives light
        // without casting, so it joins the surfaces and nothing else.
        let mut walls = surface::brush_faces(&enclosure);
        tjunction::insert_corners(&mut walls, &enclosure);
        surfaces.extend(walls);
        let mesh = SurfaceMesh::new(&surfaces);

        // Movers join the brushes after that step: their edges slide past
        // their neighbours' corners, so there is nothing fixed to insert.
        brushes.extend(movers.iter().map(Mover::hull));
        let mover_meshes: Vec<SurfaceMesh> =
            movers.iter().map(|mover| mover_mesh(&brushes[mover.brush], mover.offset())).collect();

        // What moves: the movers' brushes, after the static ones, and the
        // moving light, last.
        let brush_moves: Vec<bool> = (0..brushes.len()).map(|brush| brush >= statics).collect();
        let light_moves: Vec<bool> = (0..lights.len()).map(|light| light == moving.index).collect();

        // A still brush's volume for a still light depends only on the two,
        // not on the camera, so it's built once and kept. Every other pair's
        // is the GPU's, built each frame. Each still volume gets a slot that
        // fits it exactly, as it never changes.
        let volumes: Vec<Vec<Option<ShadowVolume>>> = lights
            .iter()
            .zip(&light_moves)
            .map(|(light, &light_moves)| {
                brushes
                    .iter()
                    .zip(&brush_moves)
                    .map(
                        |(brush, &brush_moves)| {
                            if light_moves || brush_moves { None } else { shadow_volume(brush, light) }
                        },
                    )
                    .collect()
            })
            .collect();
        let capacities: Vec<Vec<u32>> = volumes
            .iter()
            .map(|light_volumes| {
                light_volumes
                    .iter()
                    .map(|volume| volume.as_ref().map_or(0, |volume| volume.hull.triangles().count() as u32 * 3))
                    .collect()
            })
            .collect();

        log::info!(
            "shadows: {} brushes, {} surface triangles, {} lights, {} still shadow volumes",
            brushes.len(),
            mesh.triangles.len() / 3,
            lights.len(),
            volumes.iter().flatten().flatten().count(),
        );

        let mut renderer = Renderer::new(
            ctx.device(),
            ctx.queue(),
            &mesh,
            &mover_meshes,
            &brushes,
            &brush_moves,
            &light_moves,
            &capacities,
            ctx.framebuffer().texture(),
        );
        log::info!("shadows: lights accumulate in {:?}", renderer.accumulation());
        for (light, light_volumes) in volumes.iter().enumerate() {
            for (brush, volume) in light_volumes.iter().enumerate() {
                renderer.write_volume(ctx.queue(), light, brush, volume.as_ref());
            }
        }

        let (_, camera) = scene::active().viewpoints().swap_remove(0);
        Self {
            brushes,
            movers,
            lights,
            bounds,
            volumes,
            moving,
            paused: false,
            lightning,
            renderer,
            camera,
            viewpoint: 0,
            edges: true,
            view: DebugView::Off,
            sizing: START_SIZING,
            frame_time_logged: None,
            volume_tally: VolumeTally::default(),
            z_fail_count: 0,
            #[cfg(not(target_arch = "wasm32"))]
            capture: None,
            #[cfg(not(target_arch = "wasm32"))]
            bench: None,
        }
    }

    /// Moves the movers and the moving light on by `dt`.
    fn advance_motion(&mut self, queue: &wgpu::Queue, dt: Duration) {
        for mover in 0..self.movers.len() {
            if self.movers[mover].advance(dt.as_secs_f64()) {
                self.move_mover(queue, mover);
            }
        }
        if self.moving.advance(dt.as_secs_f64()) {
            self.lights[self.moving.index] = self.moving.light().fitted(self.bounds);
        }
    }

    /// Sets the scene up as `settings` asks, then starts capturing.
    #[cfg(not(target_arch = "wasm32"))]
    fn start_capture(&mut self, ctx: &CartCtx<'_>, settings: &capture::Settings) {
        match settings.view.as_deref() {
            None => {}
            Some("volumes") => self.view = DebugView::Volumes,
            Some("counts") => self.view = DebugView::Counts,
            Some(other) => log::warn!("shadows: no debug view {other:?}; use volumes or counts"),
        }
        self.advance_motion(ctx.queue(), Duration::from_secs_f64(settings.advance));
        if let Some(since) = settings.strike {
            self.lightning.hold_at(since);
            self.lights[self.lightning.index] = self.lightning.light().fitted(self.bounds);
        }
        self.capture = Some(capture::Capture::new(settings, scene::active().viewpoints().len()));
    }

    /// Moves mover `index`'s brush to where it is now, and rewrites its
    /// surfaces and its brush for the GPU, which builds its volumes.
    fn move_mover(&mut self, queue: &wgpu::Queue, index: usize) {
        let mover = &self.movers[index];
        let hull = mover.hull();
        self.renderer.write_mover(queue, index, &mover_mesh(&hull, mover.offset()));
        self.renderer.write_brush(queue, mover.brush, &hull);
        self.brushes[mover.brush] = hull;
    }
}

/// Viewpoint `index`'s name, for files and logs: spaces become underscores
/// and apostrophes go. The index past the scene's viewpoints is
/// `SHADOWS_CAMERA`'s.
#[cfg(not(target_arch = "wasm32"))]
fn viewpoint_name(index: usize) -> String {
    scene::active()
        .viewpoints()
        .get(index)
        .map_or_else(|| "camera".to_owned(), |(name, _)| name.replace(' ', "_").replace('\'', ""))
}

/// A mover's surfaces, built from its brush where it is now, `offset` from
/// its rest place, with the UVs it has at rest.
fn mover_mesh(hull: &ConvexHull, offset: DVec3) -> SurfaceMesh {
    SurfaceMesh::new(&surface::mover_faces(hull, offset))
}

/// Whether `volume` touches the near-plane pyramid, whose bounds are
/// `near_bounds`. The bounds test rejects almost every volume before the
/// separating axis test, whose edge pairs make it the costly part.
fn touches(volume: &ConvexHull, near_pyramid: &ConvexHull, near_bounds: (DVec3, DVec3)) -> bool {
    let (min, max) = volume.bounds();
    let (near_min, near_max) = near_bounds;
    min.cmple(near_max).all() && max.cmpge(near_min).all() && volume.intersects(near_pyramid)
}

/// The bounds of every brush, the movers' over their whole travel, as
/// `(min, max)`: nothing outside them can be lit.
fn scene_bounds<'a>(brushes: impl IntoIterator<Item = &'a ConvexHull>, movers: &[Mover]) -> (DVec3, DVec3) {
    let all = brushes.into_iter().map(ConvexHull::bounds).chain(movers.iter().map(Mover::extent));
    all.fold((DVec3::MAX, DVec3::MIN), |(min, max), (lo, hi)| (min.min(lo), max.max(hi)))
}

/// Screen rectangle covering the light's box, in pixels of a frame of
/// `size`, as `[x, y, width, height]`, or `None` when it is empty. Falls
/// back to the full frame when any corner is behind the camera, where
/// projecting it would be meaningless.
fn light_scissor(light: &PointLight, view_proj: Mat4, size: wgpu::Extent3d) -> Option<[u32; 4]> {
    // A light fitted to nothing lights nothing.
    if light.box_min.cmpgt(light.box_max).any() {
        return None;
    }
    let screen = Vec2::new(size.width as f32, size.height as f32);
    let (lo, hi) = (light.box_min.as_vec3(), light.box_max.as_vec3());
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let clip = view_proj * corner.extend(1.0);
        if clip.w <= 0.0 {
            return Some([0, 0, size.width, size.height]);
        }
        let ndc = Vec2::new(clip.x, clip.y) / clip.w;
        min = min.min(ndc);
        max = max.max(ndc);
    }

    // Normalised device coordinates have Y up; pixel rows count down.
    let to_pixel = |ndc: Vec2| {
        let pixel = Vec2::new(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * screen;
        pixel.clamp(Vec2::ZERO, screen)
    };
    let a = to_pixel(min);
    let b = to_pixel(max);
    let (x0, x1) = (a.x.min(b.x).floor() as u32, a.x.max(b.x).ceil() as u32);
    let (y0, y1) = (a.y.min(b.y).floor() as u32, a.y.max(b.y).ceil() as u32);
    if x1 == x0 || y1 == y0 {
        return None;
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}

geeb_main!(Shadows, "moe", "notvery", "geeb-shadows-hybrid");
