//! The render targets, sized to the framebuffer, and the bind group
//! layouts the passes read them and the lights through.
//!
//! The G-buffer holds what the lighting needs of each pixel's surface,
//! drawn once (deferred shading, in [`renderer`](super)):
//!
//! - **Depth,** with the stencil beside it. The lighting needs the
//!   surface's place in the world, and depth gives it back: the pixel's
//!   place on screen and its depth, through the inverse of the camera's
//!   transform, are a point in the world. So no position is stored.
//! - **Albedo:** the surface's own colour, the share of each colour of
//!   light it reflects.
//! - **The normal,** the direction the surface faces, after the normal
//!   map bends it.
//! - **The geometric normal,** the surface's own, before that bend, which
//!   only the trash piles' test reads.
//!
//! Each light is then shaded from it, adding into the accumulation target.
//!
//! A format's name gives its layout: `Rgba8UnormSrgb` is four 8-bit
//! channels read as 0 to 1, sRGB-encoded; `Rgb10a2Unorm` three 10-bit
//! channels and a 2-bit one; `Rg11b10Ufloat` three small unsigned floats in
//! 32 bits. Smaller formats cost less memory and bandwidth, and each is
//! chosen as the smallest that holds its value well enough.

use geeb::wgpu;

/// Depth with 8-bit stencil, and reversed Z: near maps to 1 and infinity to
/// 0, so every depth test is `Greater`, not `Less`.
///
/// Not `Depth32FloatStencil8`: on NVIDIA it takes 64 bits a pixel, and
/// counting volumes into it measured 7–45% slower, for no visible change at
/// the mall's scale. This is the depth-stencil format every adapter has. Its
/// depth is at least 24 bits, and which kind is the implementation's choice:
/// 24-bit fixed point on some GPUs (NVIDIA's, through wgpu on Vulkan), 32-bit
/// float on others. The lighting reads it back to place each pixel in the
/// world, so its precision is the lighting's too. Fixed point gains nothing
/// from reversed Z: with a near plane at 0.1, a depth step spans about
/// `z² × 6e-7`, 0.06 mm at 10 m and 2 mm at the far end of the mall's 60 m
/// hall, within the lighting's 1 cm box slack out to about 130 m.
pub(super) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// The G-buffer's surface colour. sRGB, as 8 bits are plenty for a colour no
/// brighter than 1 when spent evenly to the eye.
pub(super) const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The G-buffer's surface normals, mapped from -1..1 to 0..1. Ten bits a
/// component turn a normal by at most about a thousandth of a radian.
pub(super) const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;

/// The lights' own accumulation target, cleared after the G-buffer pass and
/// added into the frame, back in BT.709, once every light is in: 4 bytes a
/// pixel against the frame's 8, which every light's blend reads and writes.
/// Renderable only with `RG11B10UFLOAT_RENDERABLE`, which the cart
/// requires. Unsigned floats with 6, 6 and 5 bits of mantissa, so each
/// blend rounds to within about 1.5–3% of the value at any brightness,
/// dark or bright. Unsigned, so it can't hold the frame's BT.709 with wide
/// gamut as negatives; in linear BT.2020 every colour a display can show
/// is non-negative, so the lights add up in that.
pub(super) const ACCUMULATION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg11b10Ufloat;

/// The render targets and the bind groups that hold them.
pub(super) struct Targets {
    /// The framebuffer's format, which every pipeline writing the frame
    /// targets.
    pub(super) frame_format: wgpu::TextureFormat,
    pub(super) depth: wgpu::TextureView,
    pub(super) albedo: wgpu::TextureView,
    pub(super) normal: wgpu::TextureView,
    /// The surface's normal before normal mapping, for offsetting the trash
    /// piles' shadow test off the surface.
    pub(super) geometry: wgpu::TextureView,
    pub(super) gbuffer_group: wgpu::BindGroup,
    /// The lights' accumulation target, and the group the pass adding it
    /// into the frame reads it through.
    pub(super) accumulation: wgpu::TextureView,
    pub(super) accumulation_group: wgpu::BindGroup,
}

impl Targets {
    /// Every target at `framebuffer`'s size, and their groups, for
    /// `gbuffer_layout` and `accumulation_layout`.
    pub(super) fn new(
        device: &wgpu::Device,
        framebuffer: &wgpu::Texture,
        gbuffer_layout: &wgpu::BindGroupLayout,
        accumulation_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let size = framebuffer.size();
        // Every target is drawn to and then read by the lighting.
        let target = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let view = |texture: &wgpu::Texture| texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_texture = target("depth", DEPTH_FORMAT);
        let albedo = view(&target("albedo", ALBEDO_FORMAT));
        let normal = view(&target("normal", NORMAL_FORMAT));
        let geometry = view(&target("geometric normal", NORMAL_FORMAT));
        // wgpu: a depth-stencil texture is bound for sampling through a view
        // of its depth alone.
        let depth_only = depth_texture
            .create_view(&wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() });
        let entry =
            |binding, view| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) };
        let gbuffer_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("g-buffer"),
            layout: gbuffer_layout,
            entries: &[entry(0, &albedo), entry(1, &normal), entry(2, &depth_only), entry(3, &geometry)],
        });
        let accumulation = view(&target("light accumulation", ACCUMULATION_FORMAT));
        let accumulation_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light accumulation"),
            layout: accumulation_layout,
            entries: &[entry(3, &accumulation)],
        });
        Self {
            frame_format: framebuffer.format(),
            depth: view(&depth_texture),
            albedo,
            normal,
            geometry,
            gbuffer_group,
            accumulation,
            accumulation_group,
        }
    }
}

/// A layout of one uniform buffer at binding 0, seen by `visibility`.
pub(super) fn uniform_layout(
    device: &wgpu::Device,
    label: &str,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

/// A group of `buffer` alone, for a [`uniform_layout`].
pub(super) fn uniform_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("uniform group"),
        layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    })
}

/// A light as its shading reads it: its uniform, then the trash piles'
/// spheres, headers and every light's pile list, read-only.
pub(super) fn light_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: true };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("light layout"),
        entries: &[
            buffer(0, wgpu::BufferBindingType::Uniform),
            buffer(1, storage),
            buffer(2, storage),
            buffer(3, storage),
        ],
    })
}

/// The G-buffer as the lighting reads it: albedo, normal, depth and the
/// geometric normal, each read texel by texel with `textureLoad`, so with no
/// filtering and no sampler.
pub(super) fn gbuffer_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let colour = wgpu::TextureSampleType::Float { filterable: false };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("g-buffer layout"),
        entries: &[
            texture(0, colour),
            texture(1, colour),
            texture(2, wgpu::TextureSampleType::Depth),
            texture(3, colour),
        ],
    })
}

/// The lights' accumulation as the pass adding it into the frame reads it,
/// texel by texel. Binding 3 of group 3, as the shading's group 3, the
/// piles', takes the first three in the same shader.
pub(super) fn accumulation_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("accumulation layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    })
}
