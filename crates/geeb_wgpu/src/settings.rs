//! Presentation settings supplied by the cart.

/// Settings that control how GEEB presents to the window's surface.
///
/// It has no fields yet: the present is SDR only, and the present mode is
/// Fifo (vsync). Fields arrive with the features that use them.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PresentSettings;
