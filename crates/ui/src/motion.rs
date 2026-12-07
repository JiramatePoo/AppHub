//! Spring animation (Material 3 Expressive motion, ADR 0010). Values are unitless (0..1 for states, dp for positions)
//! so a DPI change mid-animation needs no conversion. Pure Rust, never panics.

use crate::tokens::SpringSpec;

/// One animated value moving toward `target` like a damped spring (mass 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    spec: SpringSpec,
}

/// Fixed integration step (s): stable for the stiffest token (3800) with semi-implicit Euler.
const STEP: f32 = 0.004;
/// A frame gap longer than this (s) means the window was asleep, hidden or dragged: jump to the end.
const MAX_DT: f32 = 0.064;

impl Spring {
    pub fn new(value: f32) -> Spring {
        Spring {
            value,
            velocity: 0.0,
            target: value,
            spec: crate::tokens::EFFECTS_DEFAULT,
        }
    }

    /// Starts moving toward `target`, keeping the current velocity (interrupted motion stays smooth).
    pub fn to(&mut self, target: f32, spec: SpringSpec) {
        self.target = if target.is_finite() { target } else { self.value };
        self.spec = spec;
    }

    /// Ends at the target at once (reduced motion).
    pub fn finish(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    /// At rest. The tolerance grows with the value: past ~16,000 (scroll positions in pixels) an f32 cannot step by
    /// 0.001, so an absolute tolerance never reached `done` and frames ran forever (2026-12-07, long winget list).
    pub fn done(&self) -> bool {
        let eps = 1e-3f32.max(self.target.abs() * 1e-5);
        (self.value - self.target).abs() < eps && self.velocity.abs() < eps * 10.0
    }

    /// Advances by `dt` seconds. Returns true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        if !dt.is_finite() || dt > MAX_DT || !self.value.is_finite() || !self.velocity.is_finite() {
            self.finish();
            return false;
        }
        let k = self.spec.stiffness.max(1.0);
        let c = 2.0 * self.spec.damping.max(0.0) * k.sqrt();
        let before = self.value;
        let mut left = dt.max(0.0);
        while left > 0.0 {
            let h = left.min(STEP);
            let accel = -k * (self.value - self.target) - c * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            left -= h;
        }
        // Stalled (no representable step left) counts as arrived.
        let stalled = self.value == before && (self.value - self.target).abs() < 1.0;
        if self.done() || stalled || !self.value.is_finite() {
            self.finish();
            return false;
        }
        true
    }
}

/// Animated values keyed by what they belong to. A linear list: a page has few moving things at a time.
#[derive(Debug)]
pub struct Anim<K: PartialEq + Copy> {
    items: Vec<(K, Spring)>,
}

impl<K: PartialEq + Copy> Default for Anim<K> {
    fn default() -> Self {
        Anim { items: Vec::new() }
    }
}

impl<K: PartialEq + Copy> Anim<K> {
    /// Current value, or `rest` when nothing animates for this key.
    pub fn value(&self, key: K, rest: f32) -> f32 {
        self.items
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(rest, |(_, s)| s.value)
    }

    /// Moves `key` from its current value (or `from`) toward `target`. With `instant`, it simply ends there.
    pub fn to(&mut self, key: K, from: f32, target: f32, spec: SpringSpec, instant: bool) {
        match self.items.iter_mut().find(|(k, _)| *k == key) {
            Some((_, s)) => s.to(target, spec),
            None => {
                let mut s = Spring::new(from);
                s.to(target, spec);
                self.items.push((key, s));
            }
        }
        if instant {
            self.items.retain(|(k, _)| *k != key);
        }
    }

    /// Jumps `key` to `value` (keeping its velocity) and lets it spring to `target` (overscroll bounce, ripple start).
    pub fn kick(&mut self, key: K, value: f32, target: f32, spec: SpringSpec) {
        if !value.is_finite() {
            return;
        }
        match self.items.iter_mut().find(|(k, _)| *k == key) {
            Some((_, s)) => {
                s.value = value;
                s.to(target, spec);
            }
            None => {
                let mut s = Spring::new(value);
                s.to(target, spec);
                self.items.push((key, s));
            }
        }
    }

    /// Stops animating `key` (its value is then the caller's resting value).
    pub fn cancel(&mut self, key: K) {
        self.items.retain(|(k, _)| *k != key);
    }

    /// Advances everything; finished springs are dropped. Returns true while anything moves.
    pub fn step(&mut self, dt: f32) -> bool {
        self.items.retain_mut(|(_, s)| s.step(dt));
        !self.items.is_empty()
    }

    /// Ends everything at its target (window minimized, motion turned off).
    pub fn finish_all(&mut self) {
        self.items.clear();
    }

    /// Drops springs whose key no longer exists on the page.
    pub fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        self.items.retain(|(k, _)| keep(k));
    }

    pub fn active(&self) -> bool {
        !self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::{EFFECTS_DEFAULT, SPATIAL_DEFAULT, SPATIAL_FAST};

    fn run(mut s: Spring, frames: usize) -> (Spring, f32) {
        let mut peak = s.value;
        for _ in 0..frames {
            if !s.step(0.016) {
                break;
            }
            peak = peak.max(s.value);
        }
        (s, peak)
    }

    #[test]
    fn settles_on_target() {
        for spec in [SPATIAL_DEFAULT, SPATIAL_FAST, EFFECTS_DEFAULT] {
            let mut s = Spring::new(0.0);
            s.to(1.0, spec);
            let (s, _) = run(s, 200);
            assert_eq!(s.value, 1.0);
            assert!(s.done());
        }
    }

    #[test]
    fn critically_damped_never_overshoots() {
        let mut s = Spring::new(0.0);
        s.to(1.0, EFFECTS_DEFAULT);
        let (_, peak) = run(s, 200);
        assert!(peak <= 1.0 + 1e-3, "{peak}");
    }

    #[test]
    fn expressive_spatial_overshoots_a_little() {
        let mut s = Spring::new(0.0);
        s.to(1.0, SPATIAL_FAST);
        let (_, peak) = run(s, 200);
        assert!(peak > 1.01 && peak < 1.3, "{peak}");
    }

    #[test]
    fn long_gap_or_bad_input_jumps_to_end() {
        let mut s = Spring::new(0.0);
        s.to(1.0, SPATIAL_DEFAULT);
        assert!(!s.step(1.0));
        assert_eq!(s.value, 1.0);
        let mut s = Spring::new(0.0);
        s.to(f32::NAN, SPATIAL_DEFAULT);
        assert!(!s.step(0.016));
        assert_eq!(s.value, 0.0);
        let mut s = Spring::new(0.0);
        s.to(1.0, SPATIAL_DEFAULT);
        assert!(!s.step(f32::NAN));
        assert_eq!(s.value, 1.0);
    }

    #[test]
    fn large_pixel_values_settle() {
        // Scroll positions of long lists (f32 steps of 0.002 and more).
        for (from, to) in [
            (16_000.0, 30_000.0),
            (30_000.0, 29_950.0),
            (100_000.0, 99_999.0),
            (0.0, 1_000_000.0),
        ] {
            let mut s = Spring::new(from);
            s.to(to, crate::tokens::SCROLL);
            let mut frames = 0;
            while s.step(0.008) {
                frames += 1;
                assert!(frames < 2_000, "{from} -> {to} never settled");
            }
            assert_eq!(s.value, to);
        }
    }

    #[test]
    fn anim_store() {
        let mut a: Anim<u32> = Anim::default();
        assert_eq!(a.value(1, 0.5), 0.5);
        a.to(1, 0.0, 1.0, EFFECTS_DEFAULT, false);
        assert!(a.active());
        assert!(a.step(0.016));
        let v = a.value(1, 0.0);
        assert!(v > 0.0 && v < 1.0);
        a.to(2, 0.0, 1.0, EFFECTS_DEFAULT, true);
        assert_eq!(a.value(2, 1.0), 1.0);
        a.retain(|k| *k != 1);
        assert!(!a.active());
        for _ in 0..100 {
            a.step(0.016);
        }
        assert!(!a.active());
    }
}
