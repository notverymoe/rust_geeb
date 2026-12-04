//! The cart: the [`Cart`] trait a game implements, what it returns from
//! [`Cart::prepare`], and the events it receives. What a cart reaches during
//! a callback, [`CartCtx`], is in `ctx`.

use std::{error::Error, fmt::Display, time::Duration};

use crate::config::CartConfig;

mod ctx;

pub use ctx::CartCtx;
pub(crate) use ctx::Requests;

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
    /// already sees. Resizing the window only sends it for a window-sized
    /// framebuffer
    /// ([`FramebufferSizing::Window`](crate::config::FramebufferSizing::Window)),
    /// which follows the surface; a fixed one stays as it is.
    FramebufferReconfigured,

    /// A capture asked for with
    /// [`CartCtx::request_capture`](crate::CartCtx::request_capture) has
    /// finished, a few runs after the request.
    ///
    /// Captures finish in the order they were requested, before `tick` and
    /// `draw`. The capture has already been logged, as information or as an
    /// error.
    #[cfg(feature = "capture")]
    CaptureFinished {
        /// The name the capture was requested with.
        name: String,

        /// The file the capture was saved to natively, or the name of the
        /// download on web; or what went wrong.
        result: Result<String, String>,
    },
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
    /// down to about `1 / max_dt` frames per second (19 by default), and runs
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
