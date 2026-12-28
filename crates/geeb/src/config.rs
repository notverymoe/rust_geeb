//! How GEEB runs a cart, as groups of settings: timing, graphics, the window,
//! files and jobs.

use std::num::NonZeroU32;

use geeb_core_files::FilesSettings;
use geeb_core_jobs::JobsSettings;
use winit::window::WindowAttributes;

use crate::time::Duration;

#[cfg(feature = "diagnostics")]
use crate::runtime::diagnostics::StartupDiagnostics;

pub use geeb_core_wgpu::{FeatureSettings, FramebufferSizing, PresentSettings};

/// How GEEB runs a cart, returned from [`Cart::prepare`](crate::Cart::prepare)
/// as part of [`PreparedCart`](crate::PreparedCart).
#[derive(Debug, Clone, Default)]
pub struct CartConfig {
    /// How often the cart ticks, and how frame times are averaged.
    pub timing: TimingSettings,

    /// The GPU features to ask for, the framebuffer and the present.
    pub graphics: GraphicsSettings,

    /// The window GEEB creates.
    pub window: WindowSettings,

    /// Where the cart's files live on each platform: `/data/`, `/save/`
    /// and, natively, the capture directory. The defaults suit most carts;
    /// `GEEB_DATA_DIR`, `GEEB_SAVE_DIR` and `GEEB_CAPTURE_DIR` override them.
    pub files: FilesSettings,

    /// How jobs run: natively, how many worker threads; on web, the least
    /// time jobs get each frame, however full the cart's are. The defaults
    /// suit most carts.
    pub jobs: JobsSettings,

    /// Scenarios to run while the GPU request is pending.
    #[cfg(feature = "diagnostics")]
    pub diagnostics: StartupDiagnostics,
}

/// What the cart asks of the GPU, and how its drawing reaches the window: the
/// framebuffer it draws to, and the present that shows it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GraphicsSettings {
    /// The optional GPU features to ask for. Defaults to the texture
    /// compression formats, whichever the device has.
    ///
    /// They're fixed once the GPU is ready. The device from
    /// [`CartCtx::device`](crate::CartCtx::device) says which were turned on.
    pub features: FeatureSettings,

    /// How GEEB presents to the window's surface.
    pub presentation: PresentSettings,

    /// How big the virtual framebuffer starts, and how it's scaled onto the
    /// window. Defaults to a fixed 640×360, integer-scaled. A cart can change
    /// it later with
    /// [`CartCtx::request_framebuffer_sizing`](crate::CartCtx::request_framebuffer_sizing).
    pub framebuffer: FramebufferSizing,
}

/// How often GEEB ticks the cart, and how it averages frame times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingSettings {
    /// The largest `dt` a tick sees, and the fallback tick's interval: when
    /// no run has started for this long, GEEB ticks the cart anyway.
    /// Defaults to 53 ms. A value below `min_dt` is raised to it.
    ///
    /// The default is kept off whole numbers of refreshes at common rates
    /// (60, 120, 144, 165, 180 and 240 Hz). A frame that misses refreshes then
    /// never lands exactly on the clamp, where its redraw would race the
    /// fallback tick.
    ///
    /// Below about `1 / max_dt` frames per second (19 fps by default), most
    /// ticks are clamped fallback ticks and game time runs slow. Raising it
    /// lowers that threshold, at the cost of larger `dt`s.
    pub max_dt: Duration,

    /// The shortest interval between ticks, so `dt` is never below it. A
    /// redraw that starts sooner after the last tick only draws, and the
    /// next tick's `dt` covers the skipped time. Defaults to 1 ms.
    ///
    /// Raising it above the display's refresh interval caps the tick rate,
    /// so some frames repeat the previous state. Zero is allowed, but then
    /// `dt` can be zero, so `tick` must not divide by it.
    pub min_dt: Duration,

    /// How far back [`PerfMon`](crate::PerfMon)'s average frame time looks.
    /// Defaults to 1 second.
    ///
    /// A longer period gives a steadier average that reacts more slowly. The
    /// average is `None` for this long after startup and after every idle
    /// stretch, such as a hidden window.
    pub period_frame_time_avg: Duration,
}

impl Default for TimingSettings {
    fn default() -> Self {
        Self {
            max_dt: Duration::from_millis(53),
            min_dt: Duration::from_millis(1),
            period_frame_time_avg: Duration::from_secs(1),
        }
    }
}

/// The window GEEB creates.
///
/// On web, the window is a canvas appended to the page, and its size comes
/// from the page's CSS, so only `title` is used there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowSettings {
    /// The window's title. Defaults to `"GEEB"`.
    pub title: String,

    /// Whether the window starts borderless fullscreen on the current
    /// monitor. Defaults to `true`. Ignored on web.
    pub fullscreen: bool,

    /// The window's width in logical pixels, when it isn't fullscreen.
    /// Defaults to 1280. Ignored on web.
    pub width: NonZeroU32,

    /// The window's height in logical pixels, when it isn't fullscreen.
    /// Defaults to 720. Ignored on web.
    pub height: NonZeroU32,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: "GEEB".to_owned(),
            fullscreen: true,
            width: NonZeroU32::new(1280).unwrap(),
            height: NonZeroU32::new(720).unwrap(),
        }
    }
}

impl WindowSettings {
    /// Converts the settings into winit's window attributes.
    ///
    /// On web, the size and fullscreen flag are skipped, because winit would
    /// set the canvas size as inline styles that override the page's CSS, and
    /// fullscreen needs a user gesture. The canvas is appended to the page's
    /// body instead.
    #[must_use]
    pub(crate) fn as_window_attributes(&self) -> WindowAttributes {
        let attributes = WindowAttributes::default().with_title(&self.title);

        #[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
        let attributes = attributes
            .with_surface_size(winit::dpi::LogicalSize::new(self.width.get(), self.height.get()))
            .with_fullscreen(self.fullscreen.then_some(winit::monitor::Fullscreen::Borderless(None)));

        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        let attributes = attributes
            .with_platform_attributes(Box::new(winit::platform::web::WindowAttributesWeb::default().with_append(true)));

        attributes
    }
}

#[cfg(test)]
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
mod tests {
    use winit::{
        dpi::{LogicalSize, Size},
        monitor::Fullscreen,
    };

    use super::*;

    /// The defaults open a borderless fullscreen window titled "GEEB", sized
    /// 1280×720 logical pixels for when it leaves fullscreen.
    #[test]
    fn default_window_attributes() {
        let attributes = WindowSettings::default().as_window_attributes();
        assert_eq!(attributes.title, "GEEB");
        assert_eq!(attributes.fullscreen, Some(Fullscreen::Borderless(None)));
        assert_eq!(attributes.surface_size, Some(Size::Logical(LogicalSize::new(1280.0, 720.0))));
    }

    /// A windowed cart gets no fullscreen mode, and its size in logical
    /// pixels, so the window scales with the desktop.
    #[test]
    fn windowed_attributes() {
        let settings = WindowSettings {
            fullscreen: false,
            width: NonZeroU32::new(800).unwrap(),
            height: NonZeroU32::new(600).unwrap(),
            ..WindowSettings::default()
        };
        let attributes = settings.as_window_attributes();
        assert_eq!(attributes.fullscreen, None);
        assert_eq!(attributes.surface_size, Some(Size::Logical(LogicalSize::new(800.0, 600.0))));
    }
}
