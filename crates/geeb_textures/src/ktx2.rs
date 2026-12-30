//! Everything that knows what a KTX2 file looks like. The rest of the crate gives it a file, and what it makes of the
//! file is the same as for any other image.
//!
//! - [`probe`]: reads the header, as each format's probe does.
//! - [`check`]: what has to be right before `ktx2` can read a file, since it panics or hangs on it otherwise.
//! - [`level`]: reads one mip level, and unpacks it.
//! - [`pixels`]: decodes files of plain pixels, for [`load`](crate::load()).
//! - [`basis`]: transcodes files of Basis Universal, for [`load_compressed`](crate::load_compressed).
//! - [`part`]: reads a file in parts, for [`load_streamed`](crate::load_streamed).
//!
//! What a texture has to be, such as its limits and which format it gets, is for `crate::load` to say.
//!
//! # The format
//!
//! A KTX2 file is little-endian, and nearly everything a probe needs is at fixed places at the start:
//!
//! - **The identifier,** 12 bytes: `AB`, `KTX 20`, then `BB 0D 0A 1A 0A`.
//! - **The header:** the Vulkan format, the width, height and depth, the number of layers, faces and levels, and
//!   the supercompression scheme. A height, depth or layer count of 0 means the texture doesn't have that
//!   dimension, and a level count of 0 asks the loader to generate mips.
//! - **The index:** where the three sections below are, and then each level, largest first.
//! - **The data format descriptor (DFD)** describes the pixels again in more detail: the colour model, whether
//!   alpha is premultiplied, and a sample for each channel, with a label.
//! - **Key/value data,** such as the tool that wrote the file. `KTXswizzle` says how to read the channels:
//!   `rrrg` marks two channels as grey and alpha. `KTXorientation` says which way the first pixel's row and
//!   column run: `rd` (right and down, the default), or `ru` for a file stored bottom row first. `KTXanimData` marks the
//!   layers as an animation's frames.
//! - **Supercompression global data,** which only ETC1S uses.
//! - **The levels,** smallest first. A cubemap's six faces sit one after another within each level.
//!
//! There are three kinds of contents, and the probe takes the first two:
//!
//! - **Plain pixels,** in an uncompressed Vulkan format.
//! - **Basis Universal,** which is transcoded to whichever compressed format the GPU has. ETC1S and UASTC files
//!   leave the Vulkan format undefined and are known by the DFD's colour model. UASTC HDR is also valid ASTC
//!   HDR, so it carries that format, and only the colour model tells the two apart.
//! - **A GPU's own compressed format,** such as BC7.
//!
//! Supercompression is on top of any of these: each level can be packed with Zstandard or zlib. ETC1S always
//! uses its own scheme, `BasisLZ`.

#[cfg(feature = "basisu")]
pub(crate) mod basis;

pub(crate) mod check;

pub(crate) mod level;

#[cfg(feature = "basisu")]
pub(crate) mod part;

pub(crate) mod pixels;

pub(crate) mod probe;

#[cfg(test)]
pub(crate) mod testing;
