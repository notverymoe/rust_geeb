//! The frame loop: a redraw that acquires, runs the cart and presents, and
//! the fallback tick that keeps the cart ticking when no redraw comes.

use geeb_core_wgpu::{Acquire, SkipReason};
use winit::event_loop::ActiveEventLoop;

use crate::{
    Cart,
    runtime::{Runtime, report::report_fatal_err_with},
    time::Timestamp,
};

impl<T: Cart + 'static> Runtime<T> {
    /// Acquires a surface texture and, if that succeeds, runs the cart and
    /// presents.
    ///
    /// The texture is acquired before the cart runs, so the cart only runs
    /// when its drawing can be shown, and reads its state after any wait for
    /// the texture. A skipped or lost acquire runs neither `tick` nor
    /// `draw`. The next redraw is requested after a present, and after an
    /// acquire timeout, which will probably succeed if tried again. Any other
    /// skip waits for an event or the fallback tick to restart redraws. A lost
    /// surface is recreated straight away.
    pub(super) fn on_redraw(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.frame_timing.mark_redraw();
        if !self.on_redraw_inner(event_loop) {
            self.frame_timing.mark_present_abandoned();
        }
    }

    fn on_redraw_inner(&mut self, event_loop: &dyn ActiveEventLoop) -> bool {
        // Early return if we're not/can't run
        if self.failed || !self.cart.is_running() {
            return false;
        }

        #[cfg(feature = "diagnostics")]
        self.run_scripted_input(event_loop);
        #[cfg(feature = "capture")]
        self.poll_captures();

        #[cfg(feature = "diagnostics")]
        self.apply_pending_surface();

        let mut surface_lost = false;
        let presented = match self.wgpu.acquire() {
            Ok(Acquire::Frame(frame)) => {
                let ran_at = Timestamp::for_redraw(self.frame_timing.mark_acquired());
                self.perf_mon.push_sample(ran_at);
                #[cfg(feature = "diagnostics")]
                if let Some(log) = &mut self.frame_time_log {
                    log.redraw(ran_at, &self.perf_mon);
                }

                Self::update_input(
                    self.window.as_deref(),
                    &mut self.input_manager,
                    self.input_gilrs.as_mut(),
                    &mut self.grab,
                    false,
                );

                let Some(requests) = self.cart.run(
                    ran_at,
                    frame.gpu(),
                    Some(&frame),
                    &self.perf_mon,
                    &self.frame_timing,
                    &mut self.input_manager,
                    &self.files,
                ) else {
                    return false;
                };

                if let Some(window) = &self.window {
                    window.pre_present_notify();

                    self.frame_timing.mark_present_called();
                    frame.present();
                    self.last_present = Some(Timestamp::now_fallback());
                    self.frame_timing.mark_present_finished();

                    window.request_redraw();

                    self.handle_requests(event_loop, requests);
                    true
                } else {
                    self.handle_requests(event_loop, requests);
                    false
                }
            }
            Ok(Acquire::Skip(SkipReason::Timeout)) => {
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                false
            }
            Ok(Acquire::Skip(_)) => false, // Skip, render nothing this time
            Ok(Acquire::SurfaceLost) => {
                surface_lost = true;
                false
            }
            Err(err) => {
                // The match still holds the borrow of `self.wgpu` from
                // `acquire`, so `self.report_fatal_err`, which takes all of
                // `self`, doesn't compile here. Report through the field and
                // set `failed` by hand instead.
                report_fatal_err_with(&self.report, &err);
                self.failed = true;
                false
            }
        };

        if surface_lost {
            self.on_surface_lost();
        }

        presented
    }

    /// Runs the fallback tick: the cart's `tick` without a `draw`, for when
    /// no run has started for `max_dt`.
    ///
    /// The tick's work is submitted but never presented. A redraw is then
    /// requested if the surface can present, so the next redraw draws this
    /// tick's update.
    ///
    /// A fallback tick at least half of `max_dt` after the last present, or
    /// before any present, means nothing was drawing, so it empties the
    /// frame-time statistics. One sooner than that follows a hitch, which
    /// the statistics keep.
    pub(super) fn on_tick(&mut self, event_loop: &dyn ActiveEventLoop) {
        #[cfg(feature = "diagnostics")]
        self.run_scripted_input(event_loop);
        #[cfg(feature = "capture")]
        self.poll_captures();

        let Some(gpu) = self.wgpu.gpu() else {
            return;
        };
        let fallback_at = Timestamp::now_fallback();
        if self.last_present.is_none() || fallback_at.since(self.last_present.unwrap()) >= self.cart.max_dt() / 2 {
            self.perf_mon.reset();
        }

        Self::update_input(
            self.window.as_deref(),
            &mut self.input_manager,
            self.input_gilrs.as_mut(),
            &mut self.grab,
            false,
        );

        let Some(requests) = self.cart.run(
            fallback_at,
            gpu,
            None,
            &self.perf_mon,
            &self.frame_timing,
            &mut self.input_manager,
            &self.files,
        ) else {
            return;
        };

        // Restarts the redraw loop after a transient skip. A hidden window just
        // holds the request until it's visible again.
        if self.wgpu.can_present()
            && let Some(window) = &self.window
        {
            window.request_redraw();
        }

        self.handle_requests(event_loop, requests);
    }
}
