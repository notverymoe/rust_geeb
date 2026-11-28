
use std::{error::Error, fmt::Display, time::Duration};

use geeb_wgpu::GpuState;

use crate::config::CartConfig;

#[cfg(feature = "diagnostics")]
use crate::runtime::diagnostics::Diagnostic;

/// Creates the cart once the GPU is ready.
///
/// It's called once, with a [`CartCtx`] for creating the cart's GPU
/// resources. An error is fatal: it's passed to the cart's [`CartReport`] and
/// GEEB exits.
pub type CartInit<T> = dyn FnOnce(&mut CartCtx<'_>) -> Result<T, Box<dyn Error>>;

/// An optional callback for the first fatal error.
///
/// It's called at most once, with the message of the first error that stops
/// GEEB, including errors from before the cart exists, such as no GPU being
/// available. The error has already been logged by then. This is where a cart
/// can show the error to the player, for example in the page on web.
pub type CartReport = Option<Box<dyn FnOnce(&(dyn Display + 'static))>>;

/// What the cart asked for during one callback.
///
/// Each context collects requests into one of these, and the runtime applies
/// them once the callback returns, so nothing changes under the cart while it
/// runs.
#[derive(Debug, Default)]
pub(crate) struct Requests {
    /// Whether the cart asked GEEB to exit.
    pub(crate) exit: bool,

    /// Diagnostics to apply, in the order they were queued.
    #[cfg(feature = "diagnostics")]
    pub(crate) diagnostics: Vec<Diagnostic>,
}

/// What a cart can reach during a callback: the GPU, the encoder GEEB
/// submits, the virtual framebuffer, and requests to GEEB.
///
/// The same context serves every callback: init, [`Cart::event`],
/// [`Cart::tick`] and [`Cart::draw`]. Each callback gets its own encoder, and
/// GEEB submits it once the callback returns, so uploads and GPU work can
/// happen in any of them. Requests, such as [`exit`](Self::exit), take
/// effect once the callback returns.
#[derive(Debug)]
pub struct CartCtx<'a> {
    /// Where the cart's requests are collected.
    pub(crate) requests: &'a mut Requests,

    /// The GPU the run's work is recorded for.
    pub(crate) gpu: &'a GpuState,

    /// The encoder for this run's work, which GEEB submits.
    pub(crate) encoder: &'a mut wgpu::CommandEncoder,

    /// The virtual framebuffer the cart renders into.
    pub(crate) framebuffer: &'a wgpu::TextureView,

    /// Whether this run draws: a surface texture has been acquired, and
    /// `draw` is called.
    #[cfg(feature = "diagnostics")]
    pub(crate) drawn_tick: bool,
}

impl<'a> CartCtx<'a> {

    /// Creates the context for one callback.
    ///
    /// `drawn_tick` is whether the run draws. It's only kept with the
    /// `diagnostics` feature.
    pub(crate) const fn new(
        requests: &'a mut Requests,
        gpu: &'a GpuState,
        encoder: &'a mut wgpu::CommandEncoder,
        framebuffer: &'a wgpu::TextureView,
        drawn_tick: bool
    ) -> Self {

       #[cfg(not(feature = "diagnostics"))]
        let _ = drawn_tick;

        Self { 
            requests, 
            gpu, 
            encoder, 
            framebuffer,
            #[cfg(feature = "diagnostics")] 
            drawn_tick,
        }
    }

}

impl<'a> CartCtx<'a> {

    /// Returns the adapter the device was opened on.
    #[must_use]
    pub const fn adapter(&self) -> &'a wgpu::Adapter {
        self.gpu.adapter()
    }

    /// Returns the device to create GPU resources on.
    #[must_use]
    pub const fn device(&self) -> &'a wgpu::Device {
        self.gpu.device()
    }

    /// Returns the queue to write buffers and textures through.
    ///
    /// Writes through the queue happen before the run's encoder is
    /// submitted, whenever in the run they're made.
    #[must_use]
    pub const fn queue(&self) -> &'a wgpu::Queue {
        self.gpu.queue()
    }

    /// Returns a view of the virtual framebuffer to render into.
    ///
    /// The framebuffer is an `Rgba16Float` texture in display-referred linear
    /// light, where 1.0 is paper white, fixed at 640×360 for now. GEEB never
    /// clears it, so its contents carry over from the previous draw.
    ///
    /// It can be rendered into, sampled, and copied into: for a copy, the
    /// view's [`texture`](wgpu::TextureView::texture) is the destination. It
    /// survives surface loss, and is only replaced when GEEB reconfigures
    /// the framebuffer, which sends [`CartEvent::FrameBufferReconfigured`].
    /// A clone of the view kept past that refers to a destroyed texture, so
    /// take the view again each callback rather than keeping it.
    ///
    /// The returned view isn't tied to this borrow of the context, so it can
    /// be held while [`encoder`](Self::encoder) borrows the context mutably.
    /// Take the view first, then the encoder.
    #[must_use]
    pub const fn framebuffer(&self) -> &'a wgpu::TextureView {
        self.framebuffer
    }

    /// Returns the encoder to record this run's work into.
    ///
    /// GEEB submits the encoder once the callback returns, whether or not the
    /// run draws. When it draws, GEEB records its present pass after the
    /// cart's work. Work recorded on a run that doesn't draw is still carried
    /// out, but never presented.
    #[must_use]
    pub const fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder
    }

    /// Returns whether this run draws. During [`Cart::tick`], `true` means
    /// [`Cart::draw`] follows in the same run, and `false` means this is the
    /// fallback tick.
    ///
    /// This is for diagnostic carts checking GEEB's loop. Game code shouldn't
    /// depend on it: prepare for drawing in `draw`, which runs whenever a
    /// frame can be shown.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub const fn drawn_tick(&self) -> bool {
        self.drawn_tick
    }

    /// Asks GEEB to exit once this run ends.
    pub const fn exit(&mut self) {
        self.requests.exit = true;
    }

    /// Queues a diagnostic, applied once this run's work has been submitted,
    /// and presented if the run draws.
    ///
    /// Diagnostics queued in one run are applied in the order they were
    /// queued.
    #[cfg(feature = "diagnostics")]
    pub fn queue_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.requests.diagnostics.push(diagnostic);
    }

}

/// An event sent to the cart through [`Cart::event`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum CartEvent {
    /// The virtual framebuffer was replaced, and the old one's texture has
    /// been destroyed.
    ///
    /// Anything built from the old view, such as a bind group that samples
    /// it, has to be rebuilt from [`CartCtx::framebuffer`] before it's used
    /// again: work that uses the old texture fails validation, which is
    /// fatal. The new size and format come from the view's
    /// [`texture`](wgpu::TextureView::texture).
    ///
    /// This is delivered in the run that replaces the framebuffer, before
    /// [`Cart::tick`] and [`Cart::draw`], so the cart can rebuild before it
    /// next renders. It isn't sent for the first framebuffer, which init
    /// already sees. Resizing the window doesn't send it either: the
    /// surface is reconfigured, but the framebuffer stays as it is.
    FrameBufferReconfigured,
}

/// What a cart's [`Cart::prepare`] returns: how to create the cart, and how
/// GEEB should run it.
pub struct PreparedCart<T: Cart> {
    /// Creates the cart once the GPU is ready.
    pub init: Box<CartInit<T>>,

    /// The window, presentation and timing settings.
    pub config: CartConfig,

    /// Called with the first fatal error, if set.
    pub report: CartReport,
}

/// A game, run by GEEB.
///
/// GEEB calls [`prepare`](Self::prepare) at startup, then runs the returned
/// [`CartInit`] once the GPU is ready, then calls [`tick`](Self::tick) and
/// [`draw`](Self::draw) until it exits. Start a cart with
/// [`geeb_main!`](crate::geeb_main).
///
/// Game logic goes in `tick` and drawing in `draw`. GEEB acquires the
/// surface texture before calling either, so `draw` only runs when its
/// drawing can be shown, while `tick` keeps running when it can't: with no
/// surface, or while the platform sends no redraws, such as for a minimised
/// window or a hidden tab.
pub trait Cart: Sized {
    /// Describes the cart before anything else starts.
    ///
    /// This runs once, before the event loop, the window and the GPU exist,
    /// and before GEEB installs its logger, so a cart can install its own
    /// logger here instead. On web, GEEB's panic hook is already installed.
    fn prepare() -> PreparedCart<Self>;

    /// Handles one event.
    ///
    /// See [`CartEvent`] for the events and when each is sent. The default
    /// implementation does nothing.
    fn event(&mut self, _ctx: &mut CartCtx<'_>, _event: CartEvent) {}

    /// Advances the game by `dt`.
    ///
    /// GEEB calls this on each redraw that acquired a surface texture, then
    /// calls [`draw`](Self::draw). When no run has started for
    /// [`max_dt`](crate::config::CartConfig::max_dt), such as while the
    /// window is minimised or the tab is hidden, GEEB calls it from the
    /// fallback tick instead, without a `draw`.
    ///
    /// A redraw skips `tick` and only draws in two cases: right after a
    /// fallback tick, so it draws that tick's update rather than running
    /// another, and when it starts less than
    /// [`min_dt`](crate::config::CartConfig::min_dt) after the previous tick.
    /// The skipped time isn't lost: the next `dt` covers it.
    ///
    /// `dt` is the time since the previous `tick`, between `min_dt` and
    /// `max_dt`. Time beyond `max_dt` is dropped, so a hitch slows the game
    /// rather than jumping it forward. Game time keeps up with the wall clock
    /// down to about `1 / max_dt` frames per second (20 by default), and runs
    /// slow below that. Browsers throttle hidden tabs to about one tick a
    /// second, so game time there advances by about `max_dt` each second.
    ///
    /// Work recorded into the encoder is always submitted, but on a fallback
    /// tick it's never presented.
    fn tick(&mut self, ctx: &mut CartCtx<'_>, dt: Duration);

    /// Draws the game into the virtual framebuffer.
    ///
    /// GEEB calls this on every redraw whose surface texture was acquired,
    /// after [`tick`](Self::tick), unless the redraw skipped `tick` (see
    /// `tick` for when). `draw` can therefore run without a `tick` before
    /// it: it should draw the cart's current state, not advance it.
    fn draw(&mut self, ctx: &mut CartCtx<'_>);
}