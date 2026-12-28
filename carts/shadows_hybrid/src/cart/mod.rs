//! The cart: what GEEB calls into. It owns the level, the lights, the
//! camera and the renderer, reads the controls each tick, and records the
//! frame each draw.
//!
//! GEEB runs a game, a *cart*, through the `Cart` trait, in this order:
//!
//! 1. `prepare`, before there's a window or a GPU: the cart says how it
//!    wants to run, here its window title, its framebuffer size and the GPU
//!    features it requires, and gives GEEB a closure to create it.
//! 2. That closure, once the GPU is ready, builds the cart: here, the
//!    level. The material's images load in a job started there, which
//!    `tick` checks on until it's done.
//! 3. Then, over and over: `event` for anything GEEB has to tell the cart,
//!    such as the framebuffer being replaced at a new size; `tick` to move
//!    the game on by the time that's passed; and `draw` to record the
//!    frame. A tick can run without a draw, such as while the window is
//!    hidden, so everything that moves does so in `tick`.
//!
//! GEEB draws into its own *framebuffer*, a texture the cart renders into,
//! and scales that onto the window itself.
//!
//! - **Load** ([`level`]): build the level once, and upload it. Jobs build
//!   the still volumes meanwhile, and a tick uploads those once they're all
//!   done.
//! - **Tick,** here: fly the camera, take the controls, and move what
//!   moves: the movers, the moving light, the lightning, and the trash
//!   balls ([`trash`]).
//! - **Draw** ([`draw`]): pick each light's volumes and record the frame.

mod draw;
mod level;
mod trash;

use std::sync::Arc;

use crate::camera::FlyCamera;
use crate::controls::{self, Actions};
use crate::geometry::hull::ConvexHull;
use crate::geometry::surface::{self, SurfaceMesh};
use crate::lights::PointLight;
use crate::lights::flashlight::Flashlight;
use crate::lights::lightning::Lightning;
use crate::lights::moving::MovingLight;
use crate::piles::Pile;
use crate::piles::ball::Ball;
use crate::renderer::{Renderer, material::Maps};
use crate::scenes::{self, movers::Mover};
use crate::settings;
#[cfg(not(target_arch = "wasm32"))]
use crate::tools::{bench, capture};
use crate::volumes::build::{StillBuild, StillVolume};
use crate::volumes::still::ShadowVolume;
use geeb::{
    CaptureTarget, Cart, CartCtx, CartEvent, PreparedCart,
    config::{CartConfig, FeatureSettings, GraphicsSettings, WindowSettings},
    jobs::{JobHandle, RecvError},
    time::{Duration, Instant},
    wgpu,
};
use glam::DVec3;

/// How often the frame time is logged, while that's on.
const FRAME_TIME_PERIOD: Duration = Duration::from_secs(2);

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
/// frame-time log. Fill is what volumes really cost, which the GPU timings
/// show, but triangles track the volumes' size and number. The moving
/// volumes' counts stay on the GPU.
#[derive(Default)]
struct VolumeTally {
    frames: u64,
    z_pass: u64,
    z_fail: u64,
}

/// The cart: the level, built once, and the camera flying through it.
pub(crate) struct Shadows {
    /// The static brushes, then the movers' brushes where they are now.
    /// They're shared with the jobs that build the still volumes.
    brushes: Vec<Arc<ConvexHull>>,
    /// The enclosure's slabs, which cast nothing but stop the aim.
    walls: Vec<ConvexHull>,
    movers: Vec<Mover>,
    /// The trash piles, which cast through the light shader's test.
    piles: Vec<Pile>,
    /// The radius of the trash ball held in front of the view, if one is.
    held: Option<f64>,
    /// Trash balls let go, falling.
    falling: Vec<Ball>,
    /// The static lights, then the lightning, the moving light and the
    /// flashlight, each fitted to `bounds` (`PointLight::fitted`).
    lights: Vec<PointLight>,
    /// The bounds of the enclosure and of every brush, wherever it moves, as
    /// `(min, max)`.
    bounds: (DVec3, DVec3),
    /// Per light, per brush: the brush's still volume, built once, `None`
    /// where it casts nothing into the light's box or where either moves, and
    /// everywhere until they're all built.
    volumes: Vec<Vec<Option<ShadowVolume>>>,
    /// The still volumes' build, while it runs. The still lights stay dark
    /// until it's done.
    still_build: Option<StillBuild>,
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
    flashlight: Flashlight,
    view: DebugView,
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
            (None, None) => settings::sizing(),
        };
        #[cfg(target_arch = "wasm32")]
        let framebuffer = settings::sizing();

        let config = CartConfig {
            window: WindowSettings {
                title: "GEEB: hybrid shadows".to_owned(),
                fullscreen: false,
                ..WindowSettings::default()
            },
            graphics: GraphicsSettings {
                // GPU timing, and a 4-byte HDR target for the lights to add up in.
                features: FeatureSettings::default().with_additional(
                    wgpu::FeaturesWebGPU::TIMESTAMP_QUERY | wgpu::FeaturesWebGPU::RG11B10UFLOAT_RENDERABLE,
                    wgpu::FeaturesWebGPU::empty(),
                ),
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
                    cart.bench = Some(bench::Bench::new(&settings, scenes::active().viewpoints().len()));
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
        // GPU readbacks from frames already submitted: timings and
        // occlusion results. On web the poll does nothing, and callbacks run
        // from the event loop.
        if let Err(error) = ctx.device().poll(wgpu::PollType::Poll) {
            log::warn!("shadows: device poll failed: {error}");
        }
        self.renderer.poll();
        self.finish_material(ctx);
        self.finish_still_volumes(ctx);

        #[cfg(not(target_arch = "wasm32"))]
        if self.tick_tools(ctx, dt) {
            return;
        }

        let Some(controller) = ctx.controller_for(0).copied() else {
            return;
        };
        self.camera.fly(&controller, dt.as_secs_f64());
        let actions = Actions::read(&controller);

        if actions.flashlight {
            self.flashlight.on = !self.flashlight.on;
            log::info!("shadows: flashlight {}", if self.flashlight.on { "on" } else { "off" });
        }

        if actions.viewpoint_steps != 0 {
            let mut viewpoints = scenes::active().viewpoints();
            let count = viewpoints.len() as i64;
            self.viewpoint = (self.viewpoint as i64 + actions.viewpoint_steps).rem_euclid(count) as usize;
            let (name, camera) = viewpoints.swap_remove(self.viewpoint);
            log::info!("shadows: viewpoint {}, {name}", self.viewpoint + 1);
            self.jump_to(camera);
        }

        if actions.pause {
            self.paused = !self.paused;
            log::info!("shadows: motion {}", if self.paused { "paused" } else { "running" });
        }
        if !self.paused {
            self.advance_motion(ctx.queue(), dt);
        }

        if actions.strike {
            self.lightning.strike();
        }
        if self.lightning.advance(dt.as_secs_f64()) {
            self.lights[self.lightning.index] = self.lightning.light().fitted(self.bounds);
        }

        if actions.debug_view {
            self.view = self.view.next();
            log::info!("shadows: debug view {:?}", self.view);
        }

        // Both targets, so one press shows the framebuffer and what the
        // present makes of it. GEEB logs where each one went.
        if actions.capture {
            ctx.request_capture(CaptureTarget::Framebuffer, "framebuffer");
            ctx.request_capture(CaptureTarget::Surface, "surface");
        }

        if actions.grab {
            self.grab(ctx.device(), ctx.queue());
        }
        self.advance_balls(ctx.device(), ctx.queue(), dt.as_secs_f64());

        if actions.frame_time {
            self.frame_time_logged = match self.frame_time_logged {
                Some(_) => None,
                None => Some(Instant::now()),
            };
            let state = if self.frame_time_logged.is_some() { "on" } else { "off" };
            log::info!("shadows: frame time logging {state}");
            self.volume_tally = VolumeTally::default();
            self.renderer.restart_report();
        }
        if let Some(logged) = self.frame_time_logged
            && logged.elapsed() >= FRAME_TIME_PERIOD
        {
            self.log_frame_time(ctx);
            self.frame_time_logged = Some(Instant::now());
        }
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        self.draw_frame(ctx);

        #[cfg(not(target_arch = "wasm32"))]
        if let Some(capture) = &mut self.capture {
            capture.draw(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(bench) = &mut self.bench {
            bench.draw(Instant::now());
        }
    }
}

impl Shadows {
    /// Puts the material's maps on once they're loaded. If they can't be, logs
    /// why and keeps the flat ones.
    fn finish_material(&mut self, ctx: &CartCtx<'_>) {
        let Some(job) = &mut self.maps else { return };
        match job.try_recv(ctx.tick()) {
            Err(RecvError::NotReady) => return,
            Ok(Ok(maps)) => {
                self.renderer.set_maps(ctx.device(), ctx.queue(), &maps);
                log::info!("shadows: material loaded");
            }
            Ok(Err(error)) => log::error!("shadows: the material can't be loaded: {error}"),
            Err(RecvError::Empty | RecvError::Cancelled) => {
                log::error!("shadows: the material can't be loaded: its job gave no result");
            }
        }
        self.maps = None;
    }

    /// Uploads the still volumes once they're all built, which lights the
    /// still lights.
    fn finish_still_volumes(&mut self, ctx: &CartCtx<'_>) {
        let Some(still) = self.still_build.as_mut().and_then(|build| build.tick(ctx)) else { return };
        let started = Instant::now();
        self.still_build = None;
        self.renderer.set_still_volumes(ctx.device(), ctx.queue(), &still);
        for StillVolume { light, brush, volume, .. } in still {
            self.volumes[light][brush] = Some(volume);
        }
        log::info!("shadows: still volumes uploaded in {:.1} ms", started.elapsed().as_secs_f64() * 1e3);
    }

    /// Moves the view to `camera`'s. Which lights were hidden from the old one
    /// says nothing of the new, so it's forgotten.
    fn jump_to(&mut self, camera: FlyCamera) {
        self.camera.jump_to(camera);
        self.renderer.forget_hidden_lights();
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

    /// Moves mover `index`'s brush to where it is now, and rewrites its
    /// surfaces and its brush for the GPU, which builds its volumes.
    fn move_mover(&mut self, queue: &wgpu::Queue, index: usize) {
        let mover = &self.movers[index];
        let hull = mover.hull();
        self.renderer.write_mover(queue, index, &mover_mesh(&hull, mover.offset()));
        self.renderer.write_brush(queue, mover.brush, &hull);
        self.brushes[mover.brush] = Arc::new(hull);
    }

    /// Logs the average frame time, the still volumes' triangles a frame,
    /// and the GPU's time per pass, since the last log.
    fn log_frame_time(&mut self, ctx: &CartCtx<'_>) {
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
        self.renderer.report("last 2 s");
    }

    /// Runs frame capture or benchmarking, if either is on, in place of the
    /// controls, and returns whether one is. They're of the whole scene, so
    /// they wait for its material and its still volumes.
    #[cfg(not(target_arch = "wasm32"))]
    fn tick_tools(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) -> bool {
        if (self.maps.is_some() || self.still_build.is_some()) && (self.capture.is_some() || self.bench.is_some()) {
            return true;
        }
        if let Some(capture) = &mut self.capture {
            match capture.tick(viewpoint_name) {
                capture::Step::Jump(index) => {
                    let camera = scenes::active()
                        .viewpoints()
                        .into_iter()
                        .nth(index)
                        .map(|(_, camera)| camera)
                        .or(capture.camera());
                    if let Some(camera) = camera {
                        self.jump_to(camera);
                    }
                }
                capture::Step::Wait => {}
                capture::Step::Done => ctx.exit(),
            }
            return true;
        }

        // Benchmarking: each viewpoint in turn, with the moving light and the
        // movers moving and the lightning dark, for steady frames.
        if let Some(bench) = &mut self.bench {
            let now = Instant::now();
            if let Some(name) = bench.finishing(now) {
                self.renderer.report(&name);
            }
            let step = bench.tick(now, viewpoint_name);
            // Nothing drawn while loading or warming up counts.
            if !bench.measuring(now) {
                self.renderer.restart_report();
            }
            match step {
                bench::Step::Jump(index) => {
                    if let Some((_, camera)) = scenes::active().viewpoints().into_iter().nth(index) {
                        self.jump_to(camera);
                    }
                }
                bench::Step::Wait => {}
                bench::Step::Done => ctx.exit(),
            }
            self.advance_motion(ctx.queue(), dt);
            return true;
        }
        false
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
        self.capture = Some(capture::Capture::new(settings, scenes::active().viewpoints().len()));
    }
}

/// Viewpoint `index`'s name, for files and logs: spaces become underscores
/// and apostrophes go. The index past the scene's viewpoints is
/// `SHADOWS_CAMERA`'s.
#[cfg(not(target_arch = "wasm32"))]
fn viewpoint_name(index: usize) -> String {
    scenes::active()
        .viewpoints()
        .get(index)
        .map_or_else(|| "camera".to_owned(), |(name, _)| name.replace(' ', "_").replace('\'', ""))
}

/// A mover's surfaces, built from its brush where it is now, `offset` from
/// its rest place, with the UVs it has at rest.
fn mover_mesh(hull: &ConvexHull, offset: DVec3) -> SurfaceMesh {
    SurfaceMesh::new(&surface::mover_faces(hull, offset))
}

/// The bounds of every brush, the movers' over their whole travel, as
/// `(min, max)`: nothing outside them can be lit.
pub(crate) fn scene_bounds<'a>(brushes: impl IntoIterator<Item = &'a ConvexHull>, movers: &[Mover]) -> (DVec3, DVec3) {
    let all = brushes.into_iter().map(ConvexHull::bounds).chain(movers.iter().map(Mover::extent));
    all.fold((DVec3::MAX, DVec3::MIN), |(min, max), (lo, hi)| (min.min(lo), max.max(hi)))
}
