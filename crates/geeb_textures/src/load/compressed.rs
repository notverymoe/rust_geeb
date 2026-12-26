// In development allows
#![allow(clippy::missing_const_for_fn)]
#![allow(clippy::unused_async)]
#![allow(unreachable_pub)]
#![allow(dead_code)]
#![allow(missing_docs)]
#![allow(clippy::missing_errors_doc)]
#![allow(unused_variables)]

mod descriptor;
mod format;
mod target;

pub use descriptor::CompressedLoadDescriptor;
pub use format::CompressedFormat;
use geeb_core_files::Files;
pub use target::CompressedTarget;

use crate::error::TextureLoadError;

use super::TextureLoad;

pub async fn load_compressed(
    files: Option<Files>,
    descriptor: CompressedLoadDescriptor<'_>,
) -> Result<TextureLoad, TextureLoadError> {
    todo!()
}
