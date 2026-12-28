//! Lightning: a very bright, distant light that flashes now and then,
//! through the room's barred window, throwing the bars' thin shadows across
//! it, or down through the mall's skylight frame
//! ([`Scene::lightning`](crate::scenes::Scene::lightning)).
//!
//! It never moves, so its volumes never change: only its colour does, and
//! only while a flash is fading. Between flashes the colour is zero, and the
//! cart skips the light altogether.

use super::PointLight;
use crate::scenes;

/// A flash's pulses, as (seconds after the strike, brightness): a strike
/// flickers rather than flashing once.
const PULSES: [(f64, f32); 3] = [(0.0, 1.0), (0.09, 0.6), (0.25, 0.9)];

/// How fast each pulse fades: its brightness falls by a factor of e every
/// this many seconds.
const FADE: f64 = 0.05;

/// When a strike is over, in seconds after it began: the last pulse has
/// faded to under 1/3000 of its peak.
const STRIKE_LENGTH: f64 = 0.25 + 8.0 * FADE;

/// The shortest and longest wait between automatic strikes, in seconds.
const WAIT: (f64, f64) = (6.0, 14.0);

/// The lightning's state: when it last struck and when it strikes next.
pub(crate) struct Lightning {
    /// Its index among the cart's lights.
    pub(crate) index: usize,
    /// Seconds since the current strike began, or `None` between strikes.
    since_strike: Option<f64>,
    /// Seconds until the next automatic strike.
    until_next: f64,
    /// The state of a xorshift generator, for the waits between strikes.
    /// The waits only need to look irregular, not be good random numbers.
    random: u64,
    /// The brightness of the light as last returned by `light`.
    brightness: f32,
}

impl Lightning {
    /// The lightning between strikes, as light `index`.
    pub(crate) const fn new(index: usize) -> Self {
        Self { index, since_strike: None, until_next: WAIT.0, random: 0x9e37_79b9_7f4a_7c15, brightness: 0.0 }
    }

    /// The light as it is now.
    pub(crate) fn light(&self) -> PointLight {
        let mut light = scenes::active().lightning();
        light.colour *= self.brightness;
        light
    }

    /// Strikes now, whatever the timer says.
    pub(crate) const fn strike(&mut self) {
        self.since_strike = Some(0.0);
    }

    /// Sets the brightness to that `since` seconds into a strike, for a
    /// still frame. Nothing moves it on but [`advance`](Self::advance).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn hold_at(&mut self, since: f64) {
        self.since_strike = Some(since);
        self.brightness = brightness(since);
    }

    /// Moves on by `dt` seconds, striking if it's time, and returns whether
    /// the brightness changed, so the light needs rewriting.
    pub(crate) fn advance(&mut self, dt: f64) -> bool {
        self.until_next -= dt;
        if self.until_next <= 0.0 {
            self.strike();
            self.until_next = self.next_wait();
        }

        if let Some(since) = &mut self.since_strike {
            *since += dt;
            if *since > STRIKE_LENGTH {
                self.since_strike = None;
            }
        }

        let brightness = self.since_strike.map_or(0.0, brightness);
        // Exact: any change at all is written, and once dark it stays at
        // exactly zero, so nothing more is.
        let changed = brightness.to_bits() != self.brightness.to_bits();
        self.brightness = brightness;
        changed
    }

    /// A wait between strikes, spread evenly over [`WAIT`].
    fn next_wait(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        // The top 53 bits, as a fraction in [0, 1).
        let fraction = (self.random >> 11) as f64 / (1_u64 << 53) as f64;
        WAIT.0 + (WAIT.1 - WAIT.0) * fraction
    }
}

/// The brightness `since` seconds into a strike, from 0 to about 1: the sum
/// of every pulse that has begun, each fading from its peak.
fn brightness(since: f64) -> f32 {
    PULSES
        .iter()
        .filter(|(start, _)| since >= *start)
        .map(|(start, peak)| peak * (-(since - start) / FADE).exp() as f32)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strike flashes, then goes fully dark once it's over.
    #[test]
    fn a_strike_flashes_then_ends() {
        let mut lightning = Lightning::new(0);
        lightning.until_next = 100.0;
        lightning.strike();
        assert!(lightning.advance(0.001));
        assert!(lightning.light().colour.max_element() > 10.0);

        for _ in 0..100 {
            lightning.advance(0.01);
        }
        assert_eq!(lightning.light().colour, glam::Vec3::ZERO);
        assert!(!lightning.advance(0.01), "a dark light was rewritten");
    }

    /// Automatic strikes keep coming, each wait within [`WAIT`].
    #[test]
    fn strikes_come_on_their_own() {
        let mut lightning = Lightning::new(0);
        for _ in 0..1000 {
            let wait = lightning.next_wait();
            assert!((WAIT.0..WAIT.1).contains(&wait), "{wait}");
        }

        let mut strikes = 0;
        let step = 1.0 / 60.0;
        for _ in 0..(60 * 60) {
            let was_dark = lightning.since_strike.is_none();
            lightning.advance(step);
            strikes += usize::from(was_dark && lightning.since_strike.is_some());
        }
        // A minute holds between 60 / 14 and 60 / 6 strikes.
        assert!((4..=10).contains(&strikes), "{strikes} strikes in a minute");
    }
}
