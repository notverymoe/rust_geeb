//! The texture streaming cart: a stress test of [`TextureUploadQueue`](geeb_util_wgpu::TextureUploadQueue).
//!
//! It uploads [`COUNT`] textures, 256² to 2048² with every mip level, about 228 MiB, and draws them as a grid while they
//! arrive. It does so three ways ([`Way`]): through the queue, one after another at the same rate, and as much in each
//! frame as the queue allows, which natively is all of it. For each it logs:
//!
//! - **usable:** when every texture had a mip level of [`USABLE`] pixels a side, enough to tell what it is.
//! - **base:** when every texture had its level of [`BASE_SIDE`] pixels, or all of it if it's smaller.
//! - **finished:** when all of them had everything.
//! - **the gaps between ticks,** before it began and while it ran, which show whether frames paid for it.
//! - **the calls:** how long each frame's `write_next` took on the thread.
//!
//! South (Space) runs them all again. The pictures are made up rather than loaded, so that only uploading is timed.
//!
//! `STREAM_RATE` sets the rate, in MiB a second, such as 20 to watch the levels arrive. A web build uses what it was set
//! to while building.

#![forbid(unsafe_code)]

mod grid;
mod pattern;
mod uploads;

use geeb::{
    Cart, CartCtx, PreparedCart,
    config::{CartConfig, FramebufferSizing, GraphicsSettings, WindowSettings},
    geeb_main,
    jobs::{JobHandle, RecvError},
    time::{Duration, Instant},
    wgpu,
};
use geeb_util_wgpu::{BASE_SIDE, TextureUpload, UploadRate};

use grid::Grid;
use pattern::{COUNT, SIZES};
use uploads::{Uploads, Way};

/// How large a mip level has to be for its texture to count as usable, in pixels a side.
const USABLE: u32 = 128;

/// How many ticks pass before each run, to let frames settle.
const SETTLING_TICKS: usize = 60;

/// How many of those count as what gaps are usual.
const IDLE_TICKS: usize = 30;

/// How many ticks after the last upload still count, since the GPU gets to it then.
const TICKS_AFTER: usize = 3;

/// How much of the data is left when each capture is taken, in hundredths.
#[cfg(feature = "capture")]
const CAPTURES: [usize; 4] = [98, 85, 40, 0];

/// The cart.
struct TextureStream {
    rate: UploadRate,
    grid: Grid,

    /// The picture for each of [`SIZES`], once they're made.
    pictures: Vec<Vec<u8>>,
    making: Option<JobHandle<Vec<Vec<u8>>>>,

    run: Option<Run>,

    /// Every texture of the run, to free them before the next.
    textures: Vec<wgpu::Texture>,
    table: String,
    last_tick_at: Option<Instant>,
}

/// One way of uploading, under way.
struct Run {
    way: Way,
    uploads: Uploads,
    started_at: Option<Instant>,

    /// The largest level of each texture that's there, in pixels a side.
    sides: [u32; COUNT],
    usable_after: Option<Duration>,
    base_after: Option<Duration>,
    finished_after: Option<Duration>,
    ticks_after: usize,

    settling: usize,
    idle_gaps: Vec<Duration>,
    gaps: Vec<Duration>,
    calls: Vec<Duration>,

    #[cfg(feature = "capture")]
    captured: usize,
}

impl TextureStream {
    fn new(ctx: &CartCtx<'_>) -> Self {
        Self {
            rate: rate(),
            grid: Grid::new(ctx),
            pictures: Vec::new(),
            making: Some(ctx.spawn(|_| async { SIZES.map(|(side, _)| pattern::picture(side)).into() })),
            run: None,
            textures: Vec::new(),
            table: String::new(),
            last_tick_at: None,
        }
    }

    /// Creates every texture, ready to upload `way`.
    fn start(&mut self, ctx: &CartCtx<'_>, way: Way) {
        self.grid.clear();
        for texture in self.textures.drain(..) {
            // Otherwise the browser keeps it until it next collects garbage.
            texture.destroy();
        }
        let mut uploads = Uploads::new(way, self.rate);
        for index in 0..COUNT {
            let side = pattern::size_of(index);
            let picture = SIZES.iter().position(|&(size, _)| size == side).expect("every size is in the table");
            let descriptor = wgpu::TextureDescriptor {
                label: Some("streamed"),
                size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                mip_level_count: side.ilog2() + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            };
            let upload = TextureUpload::new(ctx.device(), &descriptor, self.pictures[picture].clone());
            let upload = upload.expect("a picture has every level");
            self.textures.push(upload.texture().clone());
            uploads.push(index, upload);
        }
        self.run = Some(Run::new(way, uploads));
    }

    /// Starts every way from the first.
    fn start_all(&mut self, ctx: &CartCtx<'_>) {
        self.table = format!(
            "{:<8} | {:>9} | {:>7} | {:>11} | {:>16} | {:>16} | {:>16}",
            "way", "usable ms", "base ms", "finished ms", "idle gaps ms", "gaps ms", "calls ms"
        );
        log::info!("texture_stream: uploading {COUNT} textures\n{}", self.table);
        self.start(ctx, Way::ALL[0]);
    }

    /// Goes on to the way after `run`'s, or logs them all if it was the last.
    fn finish(&mut self, ctx: &mut CartCtx<'_>, run: &Run) {
        let row = run.row();
        log::info!("{row}");
        self.table.push('\n');
        self.table.push_str(&row);
        let next = Way::ALL.iter().position(|&way| way == run.way).map_or(0, |index| index + 1);
        if let Some(&way) = Way::ALL.get(next) {
            self.start(ctx, way);
            return;
        }
        let adapter = ctx.adapter().get_info();
        let bytes: usize = SIZES.iter().zip(&self.pictures).map(|(&(_, count), picture)| count * picture.len()).sum();
        log::info!(
            "texture_stream: {COUNT} textures, {} MiB, at {} MiB/s and {} KiB a write, on {:?} ({:?}); times are median, worst\n{}",
            bytes >> 20,
            self.rate.bytes_per_second >> 20,
            self.rate.write_overhead >> 10,
            adapter.name,
            adapter.backend,
            self.table
        );
        if cfg!(feature = "capture") {
            ctx.exit();
        }
    }
}

impl Run {
    const fn new(way: Way, uploads: Uploads) -> Self {
        Self {
            way,
            uploads,
            started_at: None,
            sides: [0; COUNT],
            usable_after: None,
            base_after: None,
            finished_after: None,
            ticks_after: 0,
            settling: 0,
            idle_gaps: Vec::new(),
            gaps: Vec::new(),
            calls: Vec::new(),
            #[cfg(feature = "capture")]
            captured: 0,
        }
    }

    /// Advances by a tick, `gap` after the last, and returns whether it's over.
    fn tick(&mut self, ctx: &CartCtx<'_>, grid: &mut Grid, gap: Duration, dt: Duration) -> bool {
        if self.settling < SETTLING_TICKS {
            self.settling += 1;
            if self.settling > SETTLING_TICKS - IDLE_TICKS {
                self.idle_gaps.push(gap);
            }
            return false;
        }
        // The gap before the first upload is still an idle one.
        if self.started_at.is_some() {
            self.gaps.push(gap);
        }
        if self.finished_after.is_some() {
            self.ticks_after += 1;
            return self.ticks_after >= TICKS_AFTER;
        }

        let called_at = Instant::now();
        let started_at = *self.started_at.get_or_insert(called_at);
        let ready = self.uploads.write_next(ctx.queue(), dt);
        self.calls.push(called_at.elapsed());

        for ready in ready {
            self.sides[ready.key] = ready.texture.width() >> ready.levels.start;
            grid.set(ctx.device(), ready.key, &ready.view);
        }
        if self.usable_after.is_none() && self.sides.iter().all(|&side| side >= USABLE) {
            self.usable_after = Some(started_at.elapsed());
        }
        let has_base = |(index, &side): (usize, &u32)| side >= BASE_SIDE.min(pattern::size_of(index));
        if self.base_after.is_none() && self.sides.iter().enumerate().all(has_base) {
            self.base_after = Some(started_at.elapsed());
        }
        if self.uploads.bytes_left() == 0 {
            self.finished_after = Some(started_at.elapsed());
        }
        false
    }

    /// Returns its row of the table.
    fn row(&self) -> String {
        let millis = |time: Option<Duration>| time.map_or(f64::NAN, |time| time.as_secs_f64() * 1000.0);
        let spread = |times: &[Duration]| {
            let mut times = times.to_vec();
            times.sort_unstable();
            let at = |index: usize| millis(times.get(index).copied());
            format!("{:>7.2}, {:>7.2}", at(times.len() / 2), at(times.len().saturating_sub(1)))
        };
        format!(
            "{:<8} | {:>9.0} | {:>7.0} | {:>11.0} | {} | {} | {}",
            self.way.name(),
            millis(self.usable_after),
            millis(self.base_after),
            millis(self.finished_after),
            spread(&self.idle_gaps),
            spread(&self.gaps),
            spread(&self.calls),
        )
    }
}

impl Cart for TextureStream {
    fn prepare() -> PreparedCart<Self> {
        PreparedCart {
            init: Box::new(|ctx| Ok(Self::new(ctx))),
            config: CartConfig {
                graphics: GraphicsSettings {
                    framebuffer: FramebufferSizing::Window { render_scale: 1.0 },
                    ..GraphicsSettings::default()
                },
                window: WindowSettings {
                    title: "GEEB: texture streaming".to_owned(),
                    fullscreen: false,
                    ..WindowSettings::default()
                },
                ..CartConfig::default()
            },
            report: None,
        }
    }

    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration) {
        let now = Instant::now();
        let gap = self.last_tick_at.replace(now).map_or(Duration::ZERO, |last| now - last);

        if let Some(mut handle) = self.making.take() {
            match handle.try_recv(ctx.tick()) {
                Err(RecvError::NotReady) => self.making = Some(handle),
                Err(error) => log::error!("texture_stream: the pictures weren't made: {error:?}"),
                Ok(pictures) => {
                    self.pictures = pictures;
                    self.start_all(ctx);
                }
            }
            return;
        }

        if let Some(mut run) = self.run.take() {
            let is_over = run.tick(ctx, &mut self.grid, gap, dt);
            #[cfg(feature = "capture")]
            run.capture(ctx);
            if is_over {
                self.finish(ctx, &run);
            } else {
                self.run = Some(run);
            }
        } else if !self.pictures.is_empty()
            && ctx.controller_for(0).is_some_and(|controller| controller.face.south.presses > 0)
        {
            self.start_all(ctx);
        }
    }

    fn draw(&mut self, ctx: &mut CartCtx<'_>) {
        self.grid.draw(ctx);
    }
}

#[cfg(feature = "capture")]
impl Run {
    /// Captures the queue's run at each of [`CAPTURES`].
    fn capture(&mut self, ctx: &mut CartCtx<'_>) {
        let Some(&share) = CAPTURES.get(self.captured) else { return };
        let total: usize = (0..COUNT).map(|index| (pattern::size_of(index) as usize).pow(2) * 16 / 3).sum();
        if self.way == Way::Queue && self.uploads.bytes_left() <= total / 100 * share {
            self.captured += 1;
            ctx.request_capture(geeb::CaptureTarget::Framebuffer, format!("texture-stream-{share}-left"));
        }
    }
}

/// Returns the default rate, or as many MiB a second as `STREAM_RATE` says.
fn rate() -> UploadRate {
    let built_with = option_env!("STREAM_RATE").filter(|_| cfg!(target_arch = "wasm32")).map(str::to_owned);
    let Some(value) = std::env::var("STREAM_RATE").ok().or(built_with) else { return UploadRate::default() };
    match value.parse::<u32>() {
        Ok(mib) if mib > 0 => UploadRate { bytes_per_second: u64::from(mib) << 20, ..UploadRate::default() },
        _ => {
            log::warn!("texture_stream: STREAM_RATE {value:?} isn't a positive number of MiB");
            UploadRate::default()
        }
    }
}

geeb_main!(TextureStream, "moe", "notvery", "geeb-texture-stream");
