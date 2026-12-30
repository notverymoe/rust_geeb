//! Small helpers over wgpu, each one optional.
//!
//! - [`TextureUpload`] uploads a texture a part at a time, so a large one
//!   doesn't hold up a frame, and can show its smaller mip levels before the
//!   rest arrive.
//! - [`TextureUploadQueue`] shares a budget between many of them, at an
//!   [`UploadRate`], so they're all blurry before any is sharp.
//! - [`level_channel`] brings a texture's larger mip levels to its upload
//!   after it starts, as they're loaded.
//!
//! They take a device and a queue, and know nothing of the engine. Setting
//! up the GPU, the framebuffer and the present belong to `geeb-core-wgpu`.

#![forbid(unsafe_code)]

mod upload;

pub use upload::{
    BASE_SIDE, LevelReceiver, LevelSender, ReadyTexture, TextureUpload, TextureUploadError, TextureUploadQueue,
    UploadRate, level_channel,
};
