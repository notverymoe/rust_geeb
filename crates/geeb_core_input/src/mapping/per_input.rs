//! A table with one value per [`ControllerInput`], indexed by the input
//! itself.

use std::ops::{Index, IndexMut};

use crate::controller::ControllerInput;

/// One `T` for each [`ControllerInput`], indexed by the input.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PerInput<T>([T; ControllerInput::SIZE]);

impl<T> PerInput<T> {
    /// Every value, mutably, in input order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut()
    }
}

impl<T> Index<ControllerInput> for PerInput<T> {
    type Output = T;

    fn index(&self, input: ControllerInput) -> &T {
        &self.0[input as usize]
    }
}

impl<T> IndexMut<ControllerInput> for PerInput<T> {
    fn index_mut(&mut self, input: ControllerInput) -> &mut T {
        &mut self.0[input as usize]
    }
}
