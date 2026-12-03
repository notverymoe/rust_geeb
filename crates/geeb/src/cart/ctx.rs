//! [`CartCtx`], what a cart reaches during a callback, and the requests it
//! collects for the runtime to apply.

use geeb_core_wgpu::GpuState;

use crate::runtime::{frame_timing::FrameTiming, perfmon::PerfMon};

#[cfg(feature = "diagnostics")]
use crate::runtime::diagnostics::Diagnostic;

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
/// The same context serves every callback: init,
/// [`Cart::event`](crate::Cart::event), [`Cart::tick`](crate::Cart::tick) and
/// [`Cart::draw`](crate::Cart::draw). Each callback gets its own encoder, and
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

    /// The frame-time statistics, kept by the runtime.
    pub(crate) perf_mon: &'a PerfMon,

    /// Whether this run draws: a surface texture has been acquired, and
    /// `draw` is called.
    #[cfg(feature = "diagnostics")]
    pub(crate) drawn_tick: bool,

    /// The timing of the frame being drawn and the last one presented.
    #[cfg(feature = "diagnostics")]
    pub(crate) frame_timing: &'a FrameTiming,
}

impl<'a> CartCtx<'a> {
    /// Creates the context for one callback.
    ///
    /// `drawn_tick` is whether the run draws, and `frame_timing` the
    /// runtime's frame timing. Both are only kept with the `diagnostics`
    /// feature.
    pub(crate) const fn new(
        requests: &'a mut Requests,
        gpu: &'a GpuState,
        encoder: &'a mut wgpu::CommandEncoder,
        framebuffer: &'a wgpu::TextureView,
        perf_mon: &'a PerfMon,
        drawn_tick: bool,
        frame_timing: &'a FrameTiming,
    ) -> Self {
        #[cfg(not(feature = "diagnostics"))]
        {
            let _ = drawn_tick;
            let _ = frame_timing;
        }

        Self {
            requests,
            gpu,
            encoder,
            framebuffer,
            perf_mon,
            #[cfg(feature = "diagnostics")]
            drawn_tick,
            #[cfg(feature = "diagnostics")]
            frame_timing,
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
    /// the framebuffer, which sends
    /// [`CartEvent::FramebufferReconfigured`](crate::CartEvent::FramebufferReconfigured).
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

    /// Returns the frame-time statistics: the average time between recent
    /// frames.
    ///
    /// It's there in every build, for frame-time readouts and performance
    /// overlays. In `tick` and `draw` it already includes the frame being
    /// drawn. Game logic should use `dt` instead.
    #[must_use]
    pub const fn perf_mon(&self) -> &PerfMon {
        self.perf_mon
    }

    /// Returns whether this run draws. During
    /// [`Cart::tick`](crate::Cart::tick), `true` means
    /// [`Cart::draw`](crate::Cart::draw) follows in the same run, and `false`
    /// means this is the fallback tick.
    ///
    /// This is for diagnostic carts checking GEEB's loop. Game code shouldn't
    /// depend on it: prepare for drawing in `draw`, which runs whenever a
    /// frame can be shown.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub const fn drawn_tick(&self) -> bool {
        self.drawn_tick
    }

    /// Returns the timing of the frame being drawn and of the last one
    /// presented: when `RedrawRequested` arrived, when the acquire returned,
    /// and when the present was called and returned.
    ///
    /// [`FrameTiming::current`] is the frame this run draws, in both `tick`
    /// and `draw`, and `None` in init and on the fallback tick.
    /// [`FrameTiming::previous`] is the last frame that presented.
    ///
    /// This is for timing carts checking GEEB's loop. Game code shouldn't
    /// depend on it: `dt` already carries what a game needs.
    #[must_use]
    #[cfg(feature = "diagnostics")]
    pub const fn frame_timing(&self) -> &FrameTiming {
        self.frame_timing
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
