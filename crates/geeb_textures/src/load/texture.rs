use geeb_core_jobs::yield_if_due;

use crate::{error::TextureLoadError, probe::TransferFunction};

use super::{AlphaMode, Target};

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use super::{Format, take_read_turn};

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
use crate::{
    decode::placement::Placement,
    error::{ImageError, ImageId, UnsupportedReason},
    web::image::BrowserImage,
};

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

    /// The texture's pixels, or its blocks if it's compressed, which [`TextureData::read`] gives.
    pub data: TextureData,
}

/// A texture's pixels, which may still be in the browser on web.
///
/// Dropping it frees them, wherever they are. Those in the browser aren't in wasm's memory until they're read, so read
/// a texture when it's about to be uploaded rather than keeping its bytes.
pub struct TextureData {
    /// The texture, with every image but those in `frames` written to it. It's empty until the first one is.
    bytes: Vec<u8>,

    /// How many bytes the texture is.
    length: usize,

    /// The images that are still in the browser.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    frames: Vec<Frame>,
}

/// An image that's still in the browser, with where it goes.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub(crate) struct Frame {
    pub image: BrowserImage,
    pub id: ImageId,
    pub format: Format,
    pub placement: Placement,
}

impl TextureData {
    /// Returns a texture of `length` bytes with nothing in it.
    pub(crate) const fn new(length: usize) -> Self {
        Self {
            bytes: Vec::new(),
            length,
            #[cfg(all(target_family = "wasm", target_os = "unknown"))]
            frames: Vec::new(),
        }
    }

    /// Returns the texture to write to, which is all zeros the first time.
    pub(crate) async fn bytes_mut(&mut self) -> &mut [u8] {
        if self.bytes.is_empty() {
            self.bytes = zeroed(self.length).await;
        }
        &mut self.bytes
    }

    /// Adds an image to be written when the texture is read.
    #[cfg(all(target_family = "wasm", target_os = "unknown"))]
    pub(crate) fn add_frame(&mut self, frame: Frame) {
        self.frames.push(frame);
    }

    /// Returns the pixels, tightly packed in wgpu's `MipMajor` order: mip levels one after another, largest first, and
    /// within each level its layers or slices. Samples are little-endian.
    ///
    /// It's ready at once natively. On web, pixels in the browser are copied out a few rows at a time, so await it in a
    /// job, where it yields in between. Only 128 MiB of textures are copied at once and the rest wait, so don't start a
    /// read and then leave it neither polled nor dropped.
    ///
    /// # Errors
    ///
    /// Returns [`UnsupportedReason::BrowserRead`](crate::UnsupportedReason::BrowserRead) if the browser can't give the
    /// pixels it decoded, which none is known to do.
    pub async fn read(mut self) -> Result<Box<[u8]>, TextureLoadError> {
        // Held until every frame is read, and counts the texture as well if it isn't in memory yet.
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        let _turn = if self.frames.is_empty() { None } else { Some(take_read_turn(self.length).await) };
        self.bytes_mut().await;
        #[cfg(all(target_family = "wasm", target_os = "unknown"))]
        for Frame { image, id, format, placement } in self.frames {
            let index = id.index as u8;
            image
                .read(&mut self.bytes, format, &placement, index)
                .await
                .map_err(|reason| ImageError::Unsupported(UnsupportedReason::BrowserRead(reason)).at(id))?;
        }
        Ok(self.bytes.into_boxed_slice())
    }

    /// Returns the pixels, which are always in memory natively.
    #[cfg(test)]
    #[allow(dead_code, reason = "only some formats' tests use it")]
    pub(crate) fn into_bytes(self) -> Box<[u8]> {
        let read = std::pin::pin!(self.read());
        geeb_core_files::poll_once(read).expect("it's ready at once").expect("nothing can go wrong natively")
    }
}

/// Returns `len` zeros.
///
/// Natively the system hands out zeroed memory, so they're free. On web they have to be written, which takes several
/// milliseconds for a large texture, so it yields along the way.
async fn zeroed(len: usize) -> Vec<u8> {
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
