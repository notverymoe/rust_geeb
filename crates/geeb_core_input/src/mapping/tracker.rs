//! Event-time state: each source's state against its binding, each target's
//! holders and edges, and mouse motion summed since the previous tick.

use std::collections::HashMap;

use glam::DVec2;

use super::{
    bindings::{Binding, BindingTarget},
    device::{DeviceId, SourceKey},
    per_input::PerInput,
};
use crate::{Digital, controller::ControllerInput};

#[cfg(test)]
mod tests;

/// A change on one target, from one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Press(ControllerInput),
    Release(ControllerInput),
}

/// The edges from one update of a source: on the side below rest, and on
/// the side above it.
pub type Edges = (Option<Edge>, Option<Edge>);

/// The state built as events arrive, read and partly reset by each tick.
#[derive(Debug, Default)]
pub struct Tracker {
    /// Each source's state, created at rest by its first event.
    sources: HashMap<SourceKey, SourceState>,
    /// Each target's holders and its edges since the previous tick.
    targets: PerInput<TargetState>,
    /// Mouse motion since the previous tick.
    motion: DVec2,
}

impl Tracker {
    /// Applies `value` from `key`, through `binding`.
    ///
    /// A source already held under a different binding releases what it
    /// held first, so its old targets are never left held. A momentary
    /// binding is applied, then released at once, as a separate step so the
    /// tap reads as a press and a release.
    pub fn update(&mut self, key: SourceKey, binding: Binding, value: f64) {
        let source = self.sources.entry(key).or_insert_with(|| SourceState::at_rest(binding));

        let rebound = if source.binding == binding { (None, None) } else { source.release() };
        let applied = source.update(value, binding);
        let momentary = if binding.momentary { source.update(0.0, binding) } else { (None, None) };

        self.apply([applied, rebound].into_iter().flat_map(|(below, above)| [below, above]).flatten());
        if binding.momentary {
            let (below, above) = momentary;
            self.apply([below, above].into_iter().flatten());
        }
    }

    /// Adds mouse motion to the sum since the previous tick.
    pub fn add_motion(&mut self, delta: DVec2) {
        self.motion += delta;
    }

    /// Releases everything `device` holds, with edges, and forgets its
    /// state. Its next input starts from rest.
    pub fn remove_device(&mut self, device: DeviceId) {
        self.remove_devices(|other| other == device);
    }

    /// Releases everything held by the devices `leaves` picks, with edges,
    /// and forgets their state. Their next input starts from rest.
    ///
    /// Everything is released at once, so letting go of one of two opposite
    /// directions never reads as a press of the other.
    pub fn remove_devices(&mut self, leaves: impl Fn(DeviceId) -> bool) {
        let mut edges = Vec::new();
        self.sources.retain(|key, source| {
            let stays = !leaves(key.device_id());
            if !stays {
                let (below, above) = source.release();
                edges.extend([below, above].into_iter().flatten());
            }
            stays
        });
        self.apply(edges);
        if leaves(DeviceId::KeyboardAndMouse) {
            self.motion = DVec2::ZERO;
        }
    }

    /// Releases every held target, with edges, and forgets every source's
    /// state and the motion so far.
    pub fn release_all(&mut self) {
        self.motion = DVec2::ZERO;
        self.sources.clear();
        for target in self.targets.iter_mut() {
            target.holders = 0;
        }
        for input in ControllerInput::ALL {
            self.settle(input);
        }
    }

    /// `input`'s digital state, with its edge counts reset for the next tick
    /// and its holders kept.
    pub fn take_digital(&mut self, input: ControllerInput) -> Digital {
        self.targets[input].take()
    }

    /// Each target's largest magnitude among the sources feeding it, through
    /// the side of their binding it sits on.
    #[must_use]
    pub fn magnitudes(&self) -> PerInput<f64> {
        let mut magnitude = PerInput::<f64>::default();
        for source in self.sources.values() {
            let above = &mut magnitude[source.binding.above.input];
            *above = above.max(source.value.max(0.0));
            if let Some(below) = source.binding.below {
                let below = &mut magnitude[below.input];
                *below = below.max((-source.value).max(0.0));
            }
        }
        magnitude
    }

    /// The mouse motion since the previous tick, reset for the next.
    pub fn take_motion(&mut self) -> DVec2 {
        std::mem::take(&mut self.motion)
    }

    /// Applies `edges` to the targets' holders, every press before any
    /// release, then settles each target they touched and its opposite.
    ///
    /// Settling once for the whole batch means a target handed from one side
    /// or binding to another never reads as up in between.
    fn apply(&mut self, edges: impl IntoIterator<Item = Edge, IntoIter: Clone>) {
        let edges = edges.into_iter();
        for edge in edges.clone() {
            if let Edge::Press(input) = edge {
                self.targets[input].hold();
            }
        }
        for edge in edges.clone() {
            if let Edge::Release(input) = edge {
                self.targets[input].let_go();
            }
        }
        for edge in edges {
            let (Edge::Press(input) | Edge::Release(input)) = edge;
            self.settle(input);
            if let Some(opposite) = input.opposite() {
                self.settle(opposite);
            }
        }
    }

    /// Updates whether `input` reads as down, counting the edge if it
    /// changed: it's down while held, unless its opposite is held too, since
    /// opposite directions cancel.
    fn settle(&mut self, input: ControllerInput) {
        let held = |input: ControllerInput| self.targets[input].holders > 0;
        let down = held(input) && input.opposite().is_none_or(|opposite| !held(opposite));
        self.targets[input].settle(down);
    }
}

#[cfg(test)]
impl Tracker {
    /// `input`'s holders, presses and releases.
    pub fn counts(&self, input: ControllerInput) -> (u64, u64, u64) {
        let target = &self.targets[input];
        (target.holders, target.presses, target.releases)
    }

    /// How many sources are being tracked.
    pub fn tracked(&self) -> usize {
        self.sources.len()
    }

    /// The mouse motion summed so far, left in place.
    pub const fn motion(&self) -> DVec2 {
        self.motion
    }
}

/// One source's state: the binding it last went through, its scaled value,
/// and which of the binding's sides it holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceState {
    pub binding: Binding,
    pub value: f64,
    pub held_above: bool,
    pub held_below: bool,
}

impl SourceState {
    /// A source at rest under `binding`, as its first event creates it.
    #[must_use]
    pub const fn at_rest(binding: Binding) -> Self {
        Self { binding, value: 0.0, held_above: false, held_below: false }
    }

    /// Applies `value` through `binding`, keeping the binding, and returns
    /// the edges on the sides below and above rest.
    pub fn update(&mut self, value: f64, binding: Binding) -> Edges {
        let value = binding.scale * value;
        let held_below = binding.below.is_some_and(|below| value < below.threshold_for(self.held_below));
        let held_above = value > binding.above.threshold_for(self.held_above);

        let edges = (
            Self::edge_on(binding.below, held_below, self.held_below),
            Self::edge_on(Some(binding.above), held_above, self.held_above),
        );

        self.binding = binding;
        self.held_below = held_below;
        self.held_above = held_above;
        self.value = value;

        edges
    }

    /// Returns to rest, returning a release for each side it held.
    pub fn release(&mut self) -> Edges {
        let release = |target: BindingTarget| Edge::Release(target.input);
        let edges = (
            self.binding.below.filter(|_| self.held_below).map(release),
            self.held_above.then_some(self.binding.above).map(release),
        );
        *self = Self::at_rest(self.binding);
        edges
    }

    #[must_use]
    const fn edge_on(target: Option<BindingTarget>, held: bool, was_held: bool) -> Option<Edge> {
        match (target, held, was_held) {
            (Some(target), true, false) => Some(Edge::Press(target.input)),
            (Some(target), false, true) => Some(Edge::Release(target.input)),
            _ => None,
        }
    }
}

/// One target: the sources holding it, whether it reads as down, and its
/// presses and releases since the previous tick.
///
/// Holders are physical. Whether it reads as down is settled by the tracker,
/// which also checks the target's opposite, and the edges count changes in
/// that rather than in the holders.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TargetState {
    pub holders: u64,
    pub down: bool,
    pub presses: u64,
    pub releases: u64,
}

impl TargetState {
    /// One more source holds it.
    pub const fn hold(&mut self) {
        self.holders += 1;
    }

    /// One fewer source holds it. Letting go with no holders does nothing.
    pub const fn let_go(&mut self) {
        self.holders = self.holders.saturating_sub(1);
    }

    /// Sets whether it reads as down, counting a press or a release if that
    /// changed.
    pub const fn settle(&mut self, down: bool) {
        if down && !self.down {
            self.presses += 1;
        }
        if !down && self.down {
            self.releases += 1;
        }
        self.down = down;
    }

    /// Its digital state, with the counts saturating at `u16::MAX`, then
    /// resets the counts for the next tick and keeps the rest.
    pub fn take(&mut self) -> Digital {
        let digital = Digital {
            down: self.down,
            presses: self.presses.min(u16::MAX.into()) as u16,
            releases: self.releases.min(u16::MAX.into()) as u16,
        };
        self.presses = 0;
        self.releases = 0;
        digital
    }
}
