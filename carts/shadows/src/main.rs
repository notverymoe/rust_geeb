//! Stencil shadow volumes for convex brushes, with a fly camera.
//!
//! Brushes are plane sets, as a TrenchBroom map gives them, in a
//! right-handed, Z-up world. Each brush's shadow from a bounded point light
//! is built as another plane set, so it's a closed convex hull with no
//! extrusion to infinity. The algorithm and its robustness decisions are in
//! this cart's `README.md`; `guide.md` explains them from the ground up, for
//! someone learning shadow volumes.
//!
//! Controls, in GEEB's default layout (keyboard and mouse, then pad), as
//! the cart also logs them at startup (`controls.rs`):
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
//! - Strike lightning: Tab and F, or Select and the top face button.
//! - Pause or restart the moving light and the movers: Space, or the
//!   bottom face button.
//! - Cycle the debug views (off, volumes, stencil counts): C, or the right
//!   face button.
//! - Log the frame time every 2 seconds, or stop: backquote, or Start.
//! - Log the camera pose, for frame capture: V or the middle mouse button,
//!   or the right stick's click.
//! - Capture the framebuffer and the surface as PNGs: the left mouse
//!   button or X, or the right trigger. Natively they're saved as files, and on
//!   web they're downloaded.
//!
//! The layout matches the `shadows_hybrid` cart's, whose flashlight (F) and
//! trash piles (R) this cart doesn't have. Tab, or Select, is held for the
//! second action on a button. What's set once a run comes from the
//! environment: `SHADOWS_EDGES`, set to anything, draws the edge overlay,
//! `SHADOWS_SIZING` sizes the framebuffer (`sizing_from_env`), and
//! `SHADOWS_UPLOAD` slows the material's upload (`material.rs`).
//!
//! The moving light is a stress test: every tick it moves, the shadow volume
//! of every brush in its reach, nearly all the room's, is rebuilt and written
//! into its own slot of the volume buffer (`moving.rs`). The lightning
//! (`lightning.rs`) shines through a barred window, to test thin casters.
//! A door and a lift (`movers.rs`) rebuild their own volumes for every
//! light as they move.
//!
//! Reading order:
//!
//! 1. `hull.rs`: brushes as plane sets, turned into polygons and edges.
//! 2. `shadow.rs`: one brush's shadow volume for one light, as another
//!    convex hull.
//! 3. `surface.rs`: brush faces as drawable surfaces, the level build's
//!    output.
//! 4. `tjunction.rs`: a level build step that makes surfaces watertight
//!    where brushes meet.
//! 5. `texture.rs`: planar UVs, fixed per face corner before welding.
//!    `material.rs`: the carpet every surface wears.
//! 6. This file: the level build, then the frame, step by step.
//! 7. `camera.rs`: the fly camera, its projection and its near-plane
//!    pyramid.
//! 8. `moving.rs`: the moving light and its rebuild cost. `lightning.rs`:
//!    the lightning's flashes. `movers.rs`: the door and the lift.
//!    `capture.rs` and `bench.rs`: scripted frame capture and benchmarking
//!    of viewpoints, natively. `controls.rs`: the controls, as logged.
//! 9. `renderer.rs`: the wgpu side. Every GPU object is built there, with
//!    its important options documented, so this file reads as the
//!    algorithm alone. `gpu_timer.rs`: how long its passes take.
//! 10. `scene.wgsl`: shaders.
//! 11. `scene.rs` and `mall.rs`: the two scenes, `SHADOWS_SCENE` choosing.
//!     Each piece of the room is there to show one behaviour.
//!
//! The frame:
//!
//! - Base pass: draw every surface once. This lays down depth for the whole
//!   frame and writes the ambient term.
//! - Per light, inside the screen rectangle its box covers:
//!   - Count shadow volumes into the stencil buffer. Each volume is closed,
//!     so a surface point's count is the number of volumes it lies inside.
//!     Volumes the camera's near plane might touch use z-fail counting,
//!     the rest the cheaper z-pass. Front caps, which lie on their
//!     casters' lit faces, are drawn with a depth bias of their own.
//!   - Add the light into the frame where the count is zero, each sample
//!     once.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod bench;
mod camera;
#[cfg(not(target_arch = "wasm32"))]
mod capture;
mod controls;
mod gpu_timer;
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

use camera::FlyCamera;
use geeb::{
    CaptureTarget, Cart, CartCtx, CartEvent, PreparedCart,
    config::{CartConfig, FeatureSettings, FramebufferSizing, GraphicsSettings, WindowSettings},
    geeb_main,
    input::Digital,
    jobs::{JobHandle, RecvError},
    time::{Duration, Instant},
    wgpu,
};
use glam::{DVec3, Mat4, Vec2, Vec3};
use gpu_timer::GpuTimer;
use hull::ConvexHull;
use lightning::Lightning;
use material::Maps;
use movers::Mover;
use moving::MovingLight;
use renderer::{Counting, Renderer};
use shadow::{PointLight, ShadowVolume, max_volume_vertices, shadow_volume};
use surface::SurfaceMesh;

/// How often the frame time is logged, while that's on.
const FRAME_TIME_PERIOD: Duration = Duration::from_secs(2);

/// The framebuffer sizing `SHADOWS_SIZING` asks for: `fixed`, GEEB's
/// default 640×360, or a render scale, the window's size times it. Without
/// it, render scale 1, the display's own resolution.
///
/// `prepare` reads it, before GEEB installs its logger, so a value it can't
/// use goes to standard error itself.
fn sizing_from_env() -> FramebufferSizing {
    let window = |render_scale| FramebufferSizing::Window { render_scale };
    match std::env::var("SHADOWS_SIZING").as_deref() {
        Err(_) => window(1.0),
        Ok("fixed") => FramebufferSizing::default(),
        Ok(value) => match value.parse::<f32>() {
            Ok(scale) if scale.is_finite() && scale > 0.0 => window(scale),
            _ => {
                eprintln!("shadows: SHADOWS_SIZING {value:?} isn't fixed or a positive render scale");
                window(1.0)
            }
        },
    }
}

/// Returns whether a button was pressed this tick with the chord modifier,
/// Tab or Select, held.
const fn chorded(button: Digital, modifier: Digital) -> bool {
    button.presses > 0 && modifier.down
}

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

/// Shadow-volume triangles drawn, summed over the frames since the last
/// frame-time log. Fill is what volumes really cost, which the GPU timings
/// show where the device has them; triangles track the volumes' size and
/// number.
#[derive(Default)]
struct VolumeTally {
    frames: u64,
    z_pass: u64,
    z_fail: u64,
    /// The moving light's share of both.
    moving: u64,
}

/// The cart: the level, built once, and the camera flying through it.
struct Shadows {
    /// The static brushes, then the movers' brushes where they are now.
    brushes: Vec<ConvexHull>,
    movers: Vec<Mover>,
    /// The static lights, then the lightning, then the moving light, each
    /// fitted to `bounds` (`PointLight::fitted`).
    lights: Vec<PointLight>,
    /// The bounds of the enclosure and of every brush, wherever it moves, as
    /// `(min, max)`.
    bounds: (DVec3, DVec3),
    /// Per light, per brush: the brush's shadow volume, `None` where it
    /// casts nothing into the light's box.
    volumes: Vec<Vec<Option<ShadowVolume>>>,
    moving: MovingLight,
    /// Whether the moving light and the movers are held still.
    paused: bool,
    lightning: Lightning,
    renderer: Renderer,
    /// The material's maps, while they load.
    maps: Option<JobHandle<Result<Maps, String>>>,
    camera: FlyCamera,
    /// Index into the scene's viewpoints of the last viewpoint jumped to.
    viewpoint: usize,
    /// Whether the edge overlay is drawn, from `SHADOWS_EDGES`.
    edges: bool,
    view: DebugView,
    /// When the frame time was last logged, or `None` while it isn't.
    frame_time_logged: Option<Instant>,
    volume_tally: VolumeTally,
    /// Times the GPU while frame times are logged or benchmarked.
    gpu_timer: GpuTimer,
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
            (None, None) => sizing_from_env(),
        };
        #[cfg(target_arch = "wasm32")]
        let framebuffer = sizing_from_env();

        let config = CartConfig {
            window: WindowSettings {
                title: "GEEB: shadows".to_owned(),
                fullscreen: false,
                ..WindowSettings::default()
            },
            graphics: GraphicsSettings {
                // Optional: without it, the GPU just isn't timed.
                features: FeatureSettings::default()
                    .with_additional(wgpu::FeaturesWebGPU::empty(), wgpu::FeaturesWebGPU::TIMESTAMP_QUERY),
                framebuffer,
                ..GraphicsSettings::default()
            },
            ..CartConfig::default()
        };

        PreparedCart {
            init: Box::new(move |ctx| {
                #[cfg_attr(target_arch = "wasm32", expect(unused_mut, reason = "capture is native only"))]
                let mut cart = Self::new(ctx);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(settings) = capture {
                    cart.start_capture(ctx, &settings);
                    return Ok(cart);
                } else if let Some(settings) = bench {
                    cart.bench = Some(bench::Bench::new(&settings, scene::active().viewpoints().len()));
                    return Ok(cart);
                }
                controls::log();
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
        self.gpu_timer.tick();
        self.finish_loading(ctx);
        self.renderer.material_mut().upload_next(ctx.device(), ctx.queue(), dt);

        // Captures and benchmarks are of the whole scene, so they wait for its
        // material.
        #[cfg(not(target_arch = "wasm32"))]
        if (self.maps.is_some() || self.renderer.material_mut().is_uploading())
            && (self.capture.is_some() || self.bench.is_some())
        {
            return;
        }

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
            let now = Instant::now();
            let finished = bench.finishing(now);
            let step = bench.tick(now, viewpoint_name);
            if let Some(name) = finished {
                self.gpu_timer.report(&format!("bench {name}"));
            }
            self.gpu_timer.set_on(bench.is_measuring(now));
            match step {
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

        if chorded(controller.face.north, controller.menu) {
            self.lightning.strike();
        }
        if self.lightning.advance(dt.as_secs_f64()) {
            self.update_lightning(ctx.queue());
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

        if controller.pause.presses > 0 {
            self.frame_time_logged = match self.frame_time_logged {
                Some(_) => None,
                None => Some(Instant::now()),
            };
            let state = if self.frame_time_logged.is_some() { "on" } else { "off" };
            log::info!("shadows: frame time logging {state}");
            self.gpu_timer.set_on(self.frame_time_logged.is_some());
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
                    "shadows: {} volume triangles a frame, {} z-pass and {} z-fail; {} of them the moving light's",
                    per_frame(tally.z_pass + tally.z_fail),
                    per_frame(tally.z_pass),
                    per_frame(tally.z_fail),
                    per_frame(tally.moving),
                );
            }
            self.gpu_timer.report("last frames");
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
        let mut frame = self.renderer.begin_frame(queue, ctx.encoder(), &mut self.gpu_timer, framebuffer, view_proj);
        frame.base_pass();

        let mut z_fail_count = 0;
        let mut debug_volumes = Vec::new();
        let tally = &mut self.volume_tally;
        tally.frames += 1;
        for (index, (light, volumes)) in self.lights.iter().zip(&self.volumes).enumerate() {
            // A dark light adds nothing: the lightning between flashes.
            if light.colour == Vec3::ZERO {
                continue;
            }

            // Everything this light does is confined to the screen rectangle
            // its box covers; off screen, there is nothing to do.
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

            let mut pass = frame.light_pass(index, scissor);
            let z_pass_triangles = u64::from(pass.count_volumes(&z_pass, Counting::ZPass));
            let z_fail_triangles = u64::from(pass.count_volumes(&z_fail, Counting::ZFail));
            tally.z_pass += z_pass_triangles;
            tally.z_fail += z_fail_triangles;
            if index == self.moving.index {
                tally.moving += z_pass_triangles + z_fail_triangles;
            }
            if self.view == DebugView::Counts {
                pass.show_count();
            } else {
                pass.shade_unshadowed();
            }

            if self.view == DebugView::Volumes {
                debug_volumes.push((index, z_pass, Counting::ZPass));
                debug_volumes.push((index, z_fail, Counting::ZFail));
            }
        }

        if !debug_volumes.is_empty() {
            frame.debug_volumes(&debug_volumes);
        }
        if self.edges {
            frame.edges();
        }
        frame.finish();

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

        // Shadow volumes depend only on the light and the brush, not on the
        // camera, so they are built once. Only the moving light's are
        // rebuilt, and each mover's whenever it moves.
        let volumes: Vec<Vec<Option<ShadowVolume>>> =
            lights.iter().map(|light| brushes.iter().map(|brush| shadow_volume(brush, light)).collect()).collect();

        // Each volume gets a slot of its own. A static light's volumes for
        // static brushes never change, so their slots fit them exactly; the
        // moving light's slots, and every light's for a mover, fit any
        // volume the brush can cast.
        let capacities: Vec<Vec<u32>> = volumes
            .iter()
            .enumerate()
            .map(|(light, light_volumes)| {
                light_volumes
                    .iter()
                    .zip(&brushes)
                    .enumerate()
                    .map(|(brush_index, (volume, brush))| {
                        if light == moving.index || brush_index >= statics {
                            max_volume_vertices(brush)
                        } else {
                            volume.as_ref().map_or(0, |volume| volume.hull.triangles().count() as u32 * 3)
                        }
                    })
                    .collect()
            })
            .collect();

        log::info!(
            "shadows: {} brushes, {} surface triangles, {} lights, {} shadow volumes",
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
            &lights,
            &capacities,
            ctx.framebuffer().texture(),
        );
        for (light, light_volumes) in volumes.iter().enumerate() {
            for (brush, volume) in light_volumes.iter().enumerate() {
                renderer.write_volume(ctx.queue(), light, brush, volume.as_ref());
            }
        }

        // A pass for each light, then the base pass, the debug volumes, the
        // edges and the resolve.
        let gpu_timer = GpuTimer::new(ctx.device(), ctx.queue(), lights.len() + 4);
        if !gpu_timer.is_available() {
            log::info!("shadows: this device has no timestamp queries, so the GPU isn't timed");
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
            maps: Some(material::load(ctx)),
            camera,
            viewpoint: 0,
            edges: std::env::var_os("SHADOWS_EDGES").is_some(),
            view: DebugView::Off,
            frame_time_logged: None,
            volume_tally: VolumeTally::default(),
            gpu_timer,
            z_fail_count: 0,
            #[cfg(not(target_arch = "wasm32"))]
            capture: None,
            #[cfg(not(target_arch = "wasm32"))]
            bench: None,
        }
    }

    /// Starts uploading the material's maps once they're loaded. If they can't
    /// be, logs why and keeps the flat ones.
    fn finish_loading(&mut self, ctx: &CartCtx<'_>) {
        let Some(job) = &mut self.maps else { return };
        match job.try_recv(ctx.tick()) {
            Err(RecvError::NotReady) => return,
            Ok(Ok(maps)) => {
                self.renderer.material_mut().set_maps(ctx.device(), maps);
            }
            Ok(Err(error)) => log::error!("shadows: the material can't be loaded: {error}"),
            Err(RecvError::Empty | RecvError::Cancelled) => {
                log::error!("shadows: the material can't be loaded: its job gave no result");
            }
        }
        self.maps = None;
    }

    /// Moves the movers and the moving light on by `dt`.
    fn advance_motion(&mut self, queue: &wgpu::Queue, dt: Duration) {
        // Movers first, so the moving light's rebuild sees them where
        // they are now.
        for mover in 0..self.movers.len() {
            if self.movers[mover].advance(dt.as_secs_f64()) {
                self.move_mover(queue, mover);
            }
        }
        if self.moving.advance(dt.as_secs_f64()) {
            self.rebuild_moving_light(queue);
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
            self.update_lightning(ctx.queue());
        }
        self.capture = Some(capture::Capture::new(settings, scene::active().viewpoints().len()));
    }

    /// Writes the lightning as it is now: its colour changes as a flash
    /// fades, and its volumes never do.
    fn update_lightning(&mut self, queue: &wgpu::Queue) {
        let light = self.lightning.light().fitted(self.bounds);
        self.renderer.write_light(queue, self.lightning.index, &light);
        self.lights[self.lightning.index] = light;
    }

    /// Moves mover `index`'s brush to where it is now, rewrites its
    /// surfaces, and rebuilds and writes its shadow volume for every light.
    fn move_mover(&mut self, queue: &wgpu::Queue, index: usize) {
        let mover = &self.movers[index];
        let hull = mover.hull();
        self.renderer.write_mover(queue, index, &mover_mesh(&hull, mover.offset()));
        for (light_index, (light, volumes)) in self.lights.iter().zip(&mut self.volumes).enumerate() {
            let volume = &mut volumes[mover.brush];
            *volume = shadow_volume(&hull, light);
            self.renderer.write_volume(queue, light_index, mover.brush, volume.as_ref());
        }
        self.brushes[mover.brush] = hull;
    }

    /// Rebuilds every brush's shadow volume for the moving light where it
    /// is now, and writes each into its own slot, then the light itself.
    fn rebuild_moving_light(&mut self, queue: &wgpu::Queue) {
        let started = Instant::now();
        let light = self.moving.light().fitted(self.bounds);
        let index = self.moving.index;
        let mut built = 0;
        for (brush, (hull, volume)) in self.brushes.iter().zip(&mut self.volumes[index]).enumerate() {
            *volume = shadow_volume(hull, &light);
            built += usize::from(volume.is_some());
            self.renderer.write_volume(queue, index, brush, volume.as_ref());
        }
        self.renderer.write_light(queue, index, &light);
        self.lights[index] = light;
        self.moving.record(started.elapsed(), built);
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

geeb_main!(Shadows, "moe", "notvery", "geeb-shadows");
