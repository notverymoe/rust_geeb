//! The present: drawing the virtual framebuffer onto the surface, encoded
//! for the surface's format.
//!
//! [`Presenter`] is the public part. The rest is internal:
//!
//! - `target`: [`PresentTarget`] and [`PresentEncoding`], which surface
//!   configuration produces and frames carry;
//! - `pipeline`: the render pipeline, one per target;
//! - `binding`: the bind group, one per framebuffer generation;
//! - `viewport`: where the framebuffer goes on the surface.

use crate::{
    Frame, FramebufferSizing,
    framebuffer::{self, Framebuffer},
};

mod binding;
mod pipeline;
mod target;
mod viewport;

#[cfg(feature = "capture")]
pub(crate) mod capture;

pub(crate) use target::{PresentEncoding, PresentTarget};

use binding::PresentBinding;
use pipeline::PresentPipeline;
use viewport::calculate_viewport;

/// The present shader: a full-screen triangle that samples the framebuffer,
/// clamps it and encodes it.
const SHADER_SOURCE: wgpu::ShaderModuleDescriptor = wgpu::include_wgsl!("present.wgsl");

/// The virtual framebuffer, and the pass that draws it onto the surface.
///
/// GEEB creates one along with the cart and keeps it as long as the GPU, so
/// the framebuffer survives surface loss. Carts only ever see the
/// framebuffer's view, through the runtime.
///
/// Each run goes through [`prepare`](Self::prepare) before the cart is
/// called, then [`record`](Self::record) once the cart has drawn. `prepare`
/// is the only place the framebuffer is replaced and the present's GPU
/// objects are rebuilt, so the order of those steps is fixed here rather than
/// left to the runtime.
///
/// The layouts, shader and sampler are created once. The bind group is
/// tagged with the framebuffer's generation, and the pipeline with its
/// `PresentTarget`, and each is rebuilt when its tag goes stale.
pub struct Presenter {
    /// The present shader, compiled once and shared by every pipeline.
    shader: wgpu::ShaderModule,

    /// The layout of every present bind group: a filterable texture and a
    /// filtering sampler.
    bind_group_layout: wgpu::BindGroupLayout,

    /// The layout of every present pipeline: just the bind group above.
    pipeline_layout: wgpu::PipelineLayout,

    /// Nearest when magnifying, linear when minifying.
    ///
    /// The framebuffer has a single mip level, so `textureSample` chooses by
    /// the screen-space derivative alone: upscaling gives nearest, which is
    /// pixel-exact at integer scales, and downscaling below the framebuffer's
    /// size gives the bilinear fallback. One sampler covers both, with no
    /// flag and no pipeline rebuild on resize. Addressing clamps to the edge.
    /// Used for [`FramebufferSizing::Fixed`].
    sampler: wgpu::Sampler,

    /// Linear both ways, clamped to the edge, for
    /// [`FramebufferSizing::Window`]: its framebuffer fills the surface at
    /// any scale, so magnifying is bilinear too.
    bilinear_sampler: wgpu::Sampler,

    /// How the framebuffer is sized, and so how it's scaled.
    sizing: FramebufferSizing,

    /// The framebuffer the cart renders into.
    framebuffer: Framebuffer,

    /// The bind group for the current framebuffer, or `None` until the first
    /// `prepare` with a frame.
    binding: Option<PresentBinding>,

    /// The pipeline for the current [`PresentTarget`], or `None` until the
    /// first `prepare` with a frame.
    pipeline: Option<PresentPipeline>,

    /// The pipeline for frame captures, built on the first one.
    #[cfg(feature = "capture")]
    capture_pipeline: Option<PresentPipeline>,
}

impl Presenter {
    /// Creates the presenter, with a framebuffer sized by `sizing` for a
    /// surface of `surface` physical pixels, in `format`.
    ///
    /// The framebuffer is created straight away, at generation 0, so the cart
    /// can render into it from init. The bind group and pipeline wait for the
    /// first [`prepare`](Self::prepare) with a frame, because the pipeline
    /// depends on the surface's `PresentTarget`. A window-sized framebuffer
    /// follows the surface from then on, so a `surface` that's out of date
    /// only costs one replacement.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        sizing: FramebufferSizing,
        surface: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Self {
        let (width, height) = framebuffer::size_for(sizing, surface, device.limits().max_texture_dimension_2d);
        let framebuffer = Framebuffer::new(device, width, height, format);

        let shader = device.create_shader_module(SHADER_SOURCE);

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("GEEB framebuffer present bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("GEEB framebuffer present pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            ..Default::default()
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bilinear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            shader,
            bind_group_layout,
            pipeline_layout,
            sampler,
            bilinear_sampler,
            sizing,
            framebuffer,
            binding: None,
            pipeline: None,
            #[cfg(feature = "capture")]
            capture_pipeline: None,
        }
    }

    /// Changes how the framebuffer is sized.
    ///
    /// A fixed size is requested straight away, as
    /// [`reconfigure`](Self::reconfigure) would, if it differs from the size
    /// the framebuffer is heading for. A window size is applied by the next
    /// [`prepare`](Self::prepare) with a frame, which knows the surface's
    /// size. Either way the present switches to the new scaling and filtering
    /// at that `prepare`.
    pub fn set_sizing(&mut self, sizing: FramebufferSizing) {
        self.sizing = sizing;
        if let FramebufferSizing::Fixed { width, height } = sizing
            && self.framebuffer.target_size() != (width.get(), height.get())
        {
            self.framebuffer.reconfigure(width.get(), height.get(), None);
        }
    }

    /// Asks for the framebuffer to be replaced with one of a new size, and
    /// optionally a new format.
    ///
    /// This only records the request: the current framebuffer stays valid
    /// until the next [`prepare`](Self::prepare), which replaces it. Several
    /// requests before then collapse into one, and the last one wins. A
    /// `None` format keeps the format of an earlier pending request, or
    /// otherwise the current framebuffer's.
    pub fn reconfigure(&mut self, width: u32, height: u32, format: Option<wgpu::TextureFormat>) {
        self.framebuffer.reconfigure(width, height, format);
    }

    /// Returns the framebuffer the cart renders into.
    #[must_use]
    pub const fn framebuffer(&self) -> &Framebuffer {
        &self.framebuffer
    }

    /// Gets the presenter ready for a run.
    ///
    /// Call this at the start of every run, before the cart is called, with
    /// the run's frame if it has one. With a frame and a window-sized
    /// framebuffer, it first requests the size that matches the frame's
    /// surface texture, if that differs. It then applies a pending
    /// [`reconfigure`](Self::reconfigure), replacing the framebuffer and
    /// destroying the old texture. With a frame, it also rebuilds the bind
    /// group if the framebuffer was replaced or the sizing changed its
    /// filtering, and the pipeline if the frame's `PresentTarget` differs
    /// from the last one. Without a frame, those wait for the next run that
    /// has one.
    ///
    /// No command encoder may hold unsubmitted work that uses the
    /// framebuffer when this is called. If a reconfigure is pending, that
    /// work refers to the texture destroyed here, so its submit fails
    /// validation, which is fatal. Work that's already submitted is
    /// unaffected: wgpu frees the texture once the GPU is done with it.
    ///
    /// Returns whether the framebuffer was replaced, so the runtime can tell
    /// the cart its old view is gone.
    pub fn prepare(&mut self, device: &wgpu::Device, frame: Option<&Frame<'_>>) -> bool {
        if let Some(frame) = frame
            && !self.sizing.is_integer_scaled()
        {
            let surface = frame.surface_size();
            let size = framebuffer::size_for(self.sizing, surface, device.limits().max_texture_dimension_2d);
            if size != self.framebuffer.target_size() {
                self.framebuffer.reconfigure(size.0, size.1, None);
            }
        }
        let result = self.framebuffer.apply(device);
        if let Some(frame) = frame {
            self.initialize_for(device, frame.present_target());
        }
        result
    }

    /// Records the present pass into `encoder`: it clears the frame's texture
    /// to black and draws the framebuffer into its viewport, which leaves
    /// black bars where a fixed size doesn't fill it.
    ///
    /// Record this after the cart's work, in the same submit, so the present
    /// sees everything the cart drew. Call [`prepare`](Self::prepare) with the
    /// same frame first, so the bind group and pipeline match the current
    /// framebuffer and surface.
    ///
    /// # Panics
    ///
    /// Panics if `prepare` has never been called with a frame, so there's no
    /// bind group or pipeline yet.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, frame: &Frame<'_>) {
        let pipeline = self.pipeline.as_ref().expect("Presenter::record called before Presenter::prepare had a frame");
        let binding = self.binding.as_ref().expect("Presenter::record called before Presenter::prepare had a frame");

        let view = &frame.create_view();

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GEEB present pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });

        let (vp_x, vp_y, vp_w, vp_h) = calculate_viewport(
            view.texture().width() as f32,
            view.texture().height() as f32,
            self.framebuffer.texture().width() as f32,
            self.framebuffer.texture().height() as f32,
            self.sizing.is_integer_scaled(),
        );
        pass.set_viewport(vp_x, vp_y, vp_w, vp_h, 0.0, 1.0);

        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, &binding.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl Presenter {
    /// Rebuilds whatever is stale for `present_target`: the bind group if
    /// its generation no longer matches the framebuffer's or it binds the
    /// other sampler, and the pipeline if it was built for a different
    /// target.
    fn initialize_for(&mut self, device: &wgpu::Device, present_target: PresentTarget) {
        self.update_binding(device);

        if self.pipeline.as_ref().map(|p| p.present_target) != Some(present_target) {
            log::trace!("present pipeline rebuilt for {present_target:?}");
            self.pipeline = Some(PresentPipeline::new(device, &self.shader, &self.pipeline_layout, present_target));
        }
    }

    /// Rebuilds the bind group if its generation no longer matches the
    /// framebuffer's or it binds the other sampler.
    fn update_binding(&mut self, device: &wgpu::Device) {
        let bilinear = !self.sizing.is_integer_scaled();
        if self.binding.as_ref().map(|b| (b.generation, b.bilinear)) != Some((self.framebuffer.generation(), bilinear))
        {
            log::trace!("present bind group rebuilt for framebuffer generation {}", self.framebuffer.generation());
            let sampler = if bilinear { &self.bilinear_sampler } else { &self.sampler };
            self.binding =
                Some(PresentBinding::new(device, &self.bind_group_layout, sampler, bilinear, &self.framebuffer));
        }
    }
}

#[cfg(test)]
mod tests {
    //! Tests for [`calculate_viewport`], against the fixed 640×360 framebuffer,
    //! and a check that the present shader's encoding constants match the
    //! values the pipeline sets.
    //!
    //! The viewport is always on whole pixels and always inside the surface. With
    //! integer scaling, any surface at least 640×360 gets the largest whole scale
    //! that fits, centred, with the remainder split as evenly as whole pixels
    //! allow. A smaller surface takes the fractional fallback, which fills the
    //! limiting axis exactly.
    //!
    //! A zero size never reaches the present (the surface stays unconfigured), so
    //! the smallest surface tested is 1×1.

    use super::*;

    /// The viewport for a `width`×`height` surface, with integer scaling on, as
    /// `(x, y, width, height)`.
    fn layout(width: f32, height: f32) -> (f32, f32, f32, f32) {
        calculate_viewport(width, height, 640.0, 360.0, true)
    }

    /// Exact multiples of 640×360, from 1× to 6×, fill the surface with no
    /// letterbox.
    #[test]
    fn exact_multiples_fill_the_surface() {
        for (width, height) in [(640.0, 360.0), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            assert_eq!(layout(width, height), (0.0, 0.0, width, height), "{width}×{height}");
        }
    }

    /// Desktop scaling at 125% and 150% on a 1920×1080 logical desktop.
    /// The physical sizes fall between multiples, so they round down to
    /// 3× and 4×.
    #[test]
    fn fractional_scale_factors() {
        assert_eq!(layout(2400.0, 1350.0), (240.0, 135.0, 1920.0, 1080.0));
        assert_eq!(layout(2880.0, 1620.0), (160.0, 90.0, 2560.0, 1440.0));
    }

    /// A surface with a different aspect ratio letterboxes only the axis with
    /// room to spare: 16:10 gets bars top and bottom, ultrawide at the sides.
    #[test]
    fn remainder_on_one_axis() {
        assert_eq!(layout(1920.0, 1200.0), (0.0, 60.0, 1920.0, 1080.0));
        assert_eq!(layout(3440.0, 1440.0), (440.0, 0.0, 2560.0, 1440.0));
    }

    /// An odd remainder can't split evenly, so the offset rounds down and the
    /// extra pixel goes to the right or bottom bar. A half-pixel offset would put
    /// pixel centres on texel boundaries, and nearest sampling would draw uneven
    /// texels.
    #[test]
    fn odd_remainders_stay_on_whole_pixels() {
        assert_eq!(layout(1921.0, 1081.0), (0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(layout(1923.0, 1083.0), (1.0, 1.0, 1920.0, 1080.0));
        assert_eq!(layout(1279.0, 719.0), (319.0, 179.0, 640.0, 360.0));
        // Just short of 2× on one axis drops both to 1×.
        assert_eq!(layout(1280.0, 719.0), (320.0, 179.0, 640.0, 360.0));
    }

    /// One pixel short of 640×360 on either axis takes the fallback. The limiting
    /// axis is filled exactly; the other is rounded to whole pixels and centred.
    #[test]
    fn just_under_takes_the_fallback() {
        assert_eq!(layout(639.0, 360.0), (0.0, 0.0, 639.0, 359.0));
        assert_eq!(layout(640.0, 359.0), (1.0, 0.0, 638.0, 359.0));
        assert_eq!(layout(1.0, 1.0), (0.0, 0.0, 1.0, 1.0));
    }

    /// Every fallback size fills its limiting axis exactly, and stays inside the
    /// surface. `scale * src` should equal the surface's size on that axis, but
    /// `dst / src * src` can round to just below it in `f32`, so a floor there
    /// would lose the last pixel, and centring on an unrounded size just above it
    /// would give an offset of -1.
    #[test]
    fn fallback_fills_the_limiting_axis() {
        for width in (1..640_u16).map(f32::from) {
            let (x, y, w, h) = layout(width, 360.0);
            assert_eq!((x, w), (0.0, width), "{width}×360");
            assert!(y >= 0.0 && y + h <= 360.0, "{width}×360: y {y}, height {h}");
        }
        for height in (1..360_u16).map(f32::from) {
            let (x, y, w, h) = layout(640.0, height);
            assert_eq!((y, h), (0.0, height), "640×{height}");
            assert!(x >= 0.0 && x + w <= 640.0, "640×{height}: x {x}, width {w}");
        }
    }

    /// With integer scaling off, a surface larger than the framebuffer gets the
    /// fractional scale instead of the next whole one down.
    #[test]
    fn fractional_upscale_when_integer_scaling_is_off() {
        assert_eq!(calculate_viewport(960.0, 540.0, 640.0, 360.0, false), (0.0, 0.0, 960.0, 540.0));
        assert_eq!(calculate_viewport(960.0, 540.0, 640.0, 360.0, true), (160.0, 90.0, 640.0, 360.0));
    }

    /// Fractional desktop scaling produces arbitrary physical sizes, so this
    /// checks a grid of them rather than chosen cases. At every size from
    /// 640×360 up to past 4K, the image is an exact whole multiple, the largest
    /// that fits, inside the surface, and centred to within the one pixel an odd
    /// remainder costs.
    #[test]
    fn integer_scale_holds_across_surface_sizes() {
        for width in (640_u16..=4000).step_by(7) {
            for height in (360_u16..=2300).step_by(5) {
                let scale = (width / 640).min(height / 360);
                let (x, y, w, h) = layout(f32::from(width), f32::from(height));
                let (width, height) = (f32::from(width), f32::from(height));

                assert_eq!((w, h), (640.0 * f32::from(scale), 360.0 * f32::from(scale)), "{width}×{height}");
                assert!(x >= 0.0 && x + w <= width && y >= 0.0 && y + h <= height, "{width}×{height}");
                assert!(matches!(width - w - 2.0 * x, 0.0 | 1.0), "{width}×{height}: x {x}");
                assert!(matches!(height - h - 2.0 * y, 0.0 | 1.0), "{width}×{height}: y {y}");
            }
        }
    }

    /// Every size below 640×360 on at least one axis takes the fallback. Across
    /// a grid of them, the viewport stays inside the surface, fills its limiting
    /// axis, keeps 16:9 to within half a pixel on the other axis, and is centred
    /// to within one pixel.
    #[test]
    fn fallback_holds_across_surface_sizes() {
        let narrow = (1_u16..640).flat_map(|width| (1_u16..=1200).step_by(3).map(move |height| (width, height)));
        let short = (1_u16..=2000).step_by(3).flat_map(|width| (1_u16..360).map(move |height| (width, height)));

        for (width, height) in narrow.chain(short) {
            let (x, y, w, h) = layout(f32::from(width), f32::from(height));
            let (width, height) = (f32::from(width), f32::from(height));

            assert!(w >= 1.0 && h >= 1.0, "{width}×{height}");
            assert!(x >= 0.0 && x + w <= width && y >= 0.0 && y + h <= height, "{width}×{height}");
            // These products are whole numbers well inside f32's exact range, so
            // the comparison picks the limiting axis exactly.
            if width * 360.0 <= height * 640.0 {
                // Width-limited: the height is width × 9/16, rounded.
                assert_eq!(w, width, "{width}×{height}");
                assert!((16.0 * h - 9.0 * width).abs() <= 8.0, "{width}×{height}: height {h}");
            } else {
                // Height-limited: the width is height × 16/9, rounded.
                assert_eq!(h, height, "{width}×{height}");
                assert!((9.0 * w - 16.0 * height).abs() <= 4.5, "{width}×{height}: width {w}");
            }
            assert!(matches!(width - w - 2.0 * x, 0.0 | 1.0), "{width}×{height}: x {x}");
            assert!(matches!(height - h - 2.0 * y, 0.0 | 1.0), "{width}×{height}: y {y}");
        }
    }

    /// `PresentPipeline::new` sets the shader's `TARGET_ENCODING` override from
    /// `PresentEncoding::shader_constant`, and the shader compares it against
    /// its own `TARGET_ENCODING_*` constants. Nothing else ties the two sides
    /// together, so this checks each encoding's number against the shader's
    /// constant for it. A new encoding needs a row here and a constant there.
    #[test]
    fn encoding_constants_match_the_pipeline() {
        let source = include_str!("present.wgsl");
        for (name, encoding) in [
            ("TARGET_ENCODING_SRGB_HW", PresentEncoding::HardwareSrgb),
            ("TARGET_ENCODING_SRGB_SW", PresentEncoding::SoftwareSrgb),
        ] {
            let expected = format!("const {name}: u32 = {};", encoding.shader_constant());
            assert!(source.contains(&expected), "present.wgsl should declare `{expected}`");
        }
    }
}
