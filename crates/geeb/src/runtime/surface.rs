//! The window and its surface, and what wgpu delivers from outside the
//! event loop: the GPU request's result, uncaptured errors and device loss.

use std::sync::Arc;

use winit::{event_loop::ActiveEventLoop, window::Window};

use crate::{
    Cart,
    runtime::{Runtime, wgpu_mailbox},
};

impl<T: Cart + 'static> Runtime<T> {
    /// Creates the window from the window settings. Failing to create it is
    /// fatal.
    pub(super) fn initialize_window(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attrib = self.window_settings.as_window_attributes();
        self.window = Some(match event_loop.create_window(attrib) {
            Ok(window) => Arc::<dyn Window>::from(window),
            Err(err) => {
                self.report_fatal_err(&err);
                return;
            }
        });
    }

    /// Creates a surface for `display`, and starts the GPU request if this is
    /// the first surface.
    ///
    /// `width` and `height` are the window's size in physical pixels.
    pub(super) fn create_surface(&mut self, display: wgpu::SurfaceTarget<'static>, width: u32, height: u32) {
        match self.wgpu.surface_available(display, width, height) {
            Ok(Some(gpu_req)) => {
                #[cfg(feature = "diagnostics")]
                let gpu_req = super::diagnostics::handle_startup(&self.startup_diagnostics, gpu_req);

                self.mailbox.wait_for_gpu(gpu_req, self.proxy.clone());

                #[cfg(feature = "diagnostics")]
                self.apply_pending_surface();
            }
            Ok(None) => {
                // Already requested / fulfilled
            }
            Err(err) => {
                self.report_fatal_err(&err);
            }
        }
    }

    /// Passes the GPU to the context if the request has finished. A failed
    /// request is fatal.
    ///
    /// With the `expect-compressed-textures` feature, warns if the device has
    /// neither set of compressed texture formats.
    ///
    /// Does nothing once something has failed, since GEEB is exiting.
    pub(super) fn handle_wgpu_receive(&mut self) {
        if self.failed {
            return;
        }
        match self.mailbox.try_recv_gpu() {
            Ok(None) => {}
            Ok(Some((Ok(gpu), messages))) => {
                if let Err(e) = self.wgpu.gpu_arrived(gpu, messages) {
                    self.report_fatal_err(&e);
                }

                // Every adapter has BC, or both ETC2 and ASTC, so having neither
                // nearly always means the cart's settings replaced the defaults.
                #[cfg(feature = "expect-compressed-textures")]
                if let Some(gpu) = self.wgpu.gpu() {
                    let has_bc =
                        gpu.device().features().features_webgpu.contains(wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_BC);
                    let has_astc = gpu.device().features().features_webgpu.contains(
                        wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_ASTC | wgpu::FeaturesWebGPU::TEXTURE_COMPRESSION_ETC2,
                    );
                    if !has_bc && !has_astc {
                        log::warn!(
                            "No compressed texture formats are enabled, so textures will take more GPU memory. \
                             To keep them, start from `FeatureSettings::default()` and use `with_additional`. \
                             If this is intentional, turn off geeb's `expect-compressed-textures` feature."
                        );
                    }
                }
            }
            Ok(Some((Err(err), _))) => {
                self.report_fatal_err(&err);
            }
            Err(err) => {
                self.report_fatal_err(&err);
            }
        }
    }

    /// Handles every waiting wgpu message. Uncaptured errors and device loss
    /// are both fatal.
    ///
    /// Does nothing once something has failed, so the errors that often
    /// follow a first failure (several at once on web) aren't logged as more
    /// fatal errors. Messages already waiting in the same drain as the first
    /// failure are still logged; only the first reaches the cart's report.
    pub(super) fn handle_wgpu_mailbox(&mut self) {
        if self.failed {
            return;
        }
        while let Some(event) = self.mailbox.next_message() {
            match event {
                wgpu_mailbox::WgpuMailboxMessage::ErrorMessage(msg) => {
                    self.report_fatal_disp(&msg);
                }
                wgpu_mailbox::WgpuMailboxMessage::LostMessage(msg) => {
                    self.report_fatal_disp(&msg);
                    self.wgpu.device_lost(msg);
                }
            }
        }
    }

    /// Recreates the surface after an acquire found it lost.
    ///
    /// The mailbox is drained first, because a lost surface can be the first
    /// sign of a lost device, and recreating the surface then would only hide
    /// the real error.
    pub(super) fn on_surface_lost(&mut self) {
        self.handle_wgpu_mailbox();
        if self.failed {
            return;
        }

        let Some(window) = self.window.clone() else {
            return;
        };

        let size = window.surface_size();
        self.create_surface(Arc::clone(&window).into(), size.width, size.height);

        window.request_redraw();
    }
}
