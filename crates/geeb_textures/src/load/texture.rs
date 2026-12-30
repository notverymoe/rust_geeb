use geeb_core_jobs::yield_if_due;
use geeb_util_wgpu::{TextureUpload, TextureUploadError};

use crate::probe::TransferFunction;

use super::{AlphaMode, Target};

/// A loaded texture, with what's needed to create and fill it in wgpu.
pub struct TextureLoad {
    /// The texture's format. It's the one [`load`](crate::load) was asked for, and a compressed load picks it to suit the
    /// device.
    pub format: wgpu::TextureFormat,

    /// The kind of texture the load asked for.
    pub target: Target,

    /// The width, height, and depth or layers of the largest mip level.
    pub size: [u32; 3],

    /// How many mip levels there are, the largest included.
    pub mip_levels: u32,

    /// Whether colour is multiplied by alpha. A texture from opaque images is both, and has whichever the load asked
    /// for.
    pub alpha_mode: AlphaMode,

    /// What the images say their colour values stand for, or `None` if they don't say or don't agree. It's what the
    /// load asked for if it did.
    pub transfer_function: Option<TransferFunction>,

    /// The columns and rows of tiles in the image, faces of a cubemap included, or `[1, 1]` if it isn't a sheet.
    /// The tile at a column and row is layer `row * columns + column`, or stays there in a 2D sheet.
    pub grid: [u32; 2],

    /// The texture's pixels, or its blocks if it's compressed, tightly packed in wgpu's `MipMajor` order: mip levels one
    /// after another, largest first, and within each level its layers or slices. Samples are little-endian.
    pub data: Box<[u8]>,
}

impl TextureLoad {
    /// Returns what to create the texture with, for sampling it in a shader.
    ///
    /// Its `texture_binding_view_dimension` is the load's [`target`](Self::target), so that
    /// [`TextureUpload::ready_view`] is a cubemap for a cubemap, and an array for an array of one layer. To change
    /// anything, such as the usage, take the rest from this and give it to [`TextureUpload::new`] with
    /// [`data`](Self::data).
    #[must_use]
    pub const fn descriptor<'a>(&self, label: &'a str) -> wgpu::TextureDescriptor<'a> {
        texture_descriptor(self.target, self.size, self.mip_levels, self.format, label)
    }

    /// Creates the texture on the GPU as [`descriptor`](Self::descriptor) says, and returns its upload, which takes the
    /// data. Call its [`write_next`](TextureUpload::write_next) once a frame until it's finished.
    ///
    /// A texture loaded without the device's limits, for the CPU, can be too large to create.
    ///
    /// # Errors
    ///
    /// Returns an error if [`data`](Self::data) was changed to another length since it was loaded.
    pub fn into_upload(self, device: &wgpu::Device, label: &str) -> Result<TextureUpload, TextureUploadError> {
        TextureUpload::new(device, &self.descriptor(label), self.data)
    }
}

/// Returns what to create a texture with, for a load's `target`.
pub(crate) const fn texture_descriptor(
    target: Target,
    size: [u32; 3],
    mip_levels: u32,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::TextureDescriptor<'_> {
    let (dimension, view) = match target {
        Target::D1 => (wgpu::TextureDimension::D1, wgpu::TextureViewDimension::D1),
        Target::D2 | Target::D2Sheet(_) => (wgpu::TextureDimension::D2, wgpu::TextureViewDimension::D2),
        Target::D2Array(_) => (wgpu::TextureDimension::D2, wgpu::TextureViewDimension::D2Array),
        Target::Cubemap => (wgpu::TextureDimension::D2, wgpu::TextureViewDimension::Cube),
        Target::D3(_) => (wgpu::TextureDimension::D3, wgpu::TextureViewDimension::D3),
    };
    let [width, height, depth_or_array_layers] = size;
    wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers },
        mip_level_count: mip_levels,
        sample_count: 1,
        dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING.union(wgpu::TextureUsages::COPY_DST),
        view_formats: &[],
        texture_binding_view_dimension: Some(view),
    }
}

/// Returns `len` zeros.
///
/// Natively the system hands out zeroed memory, so they're free. On web they have to be written, which takes several
/// milliseconds for a large texture, so it yields along the way.
pub(crate) async fn zeroed(len: usize) -> Vec<u8> {
    /// How many are written at a time.
    const STEP: usize = 4 * 1024 * 1024;

    if cfg!(not(target_family = "wasm")) {
        return vec![0; len];
    }
    let mut zeros = Vec::with_capacity(len);
    while zeros.len() < len {
        zeros.resize(len.min(zeros.len() + STEP), 0);
        yield_if_due().await;
    }
    zeros
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Tiling;

    #[test]
    fn a_texture_binds_as_the_target_that_was_asked_for() {
        use wgpu::{TextureDimension as Texture, TextureViewDimension as View};

        for (target, layers, dimension, view) in [
            (Target::D1, 1, Texture::D1, View::D1),
            (Target::D2, 1, Texture::D2, View::D2),
            (Target::D2Sheet(Tiling::NONE), 1, Texture::D2, View::D2),
            // wgpu would take these two for a 2D texture and an array.
            (Target::D2Array(Tiling::NONE), 1, Texture::D2, View::D2Array),
            (Target::Cubemap, 6, Texture::D2, View::Cube),
            (Target::D3(Tiling::NONE), 4, Texture::D3, View::D3),
        ] {
            let texture = TextureLoad {
                format: wgpu::TextureFormat::Rgba8Unorm,
                target,
                size: [8, 8, layers],
                mip_levels: 3,
                alpha_mode: AlphaMode::Straight,
                transfer_function: None,
                grid: [1, 1],
                data: Box::default(),
            };
            let descriptor = texture.descriptor("door");
            assert_eq!((descriptor.dimension, descriptor.texture_binding_view_dimension), (dimension, Some(view)));
            assert_eq!((descriptor.size.depth_or_array_layers, descriptor.mip_level_count), (layers, 3));
        }
    }
}
