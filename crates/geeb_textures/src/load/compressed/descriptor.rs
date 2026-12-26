use crate::{
    limits::Limits,
    load::{AlphaMode, ImageSource},
    probe::TransferFunction,
};

use super::{CompressedFormat, CompressedTarget};

pub struct CompressedLoadDescriptor<'a> {
    limits: Limits,
    target: CompressedTarget,
    channels: CompressedFormat,
    alpha_mode: Option<AlphaMode>,
    transfer_function: Option<TransferFunction>,
    source: ImageSource<'a>,
}
