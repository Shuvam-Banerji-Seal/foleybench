//! Values that change over time, and the shapes of fades.

use crate::Time;
use serde::{Deserialize, Serialize};

/// How a fade moves from silence to full level.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Two of these crossing keep the same loudness for unrelated sounds.
    #[default]
    EqualPower,
    /// Two of these crossing keep the same level for matching sounds.
    Linear,
    SCurve,
    /// Rises quickly, then settles.
    Log,
    /// Starts slowly, then rises.
    Exp,
    /// Bent by hand: -1 is like `Exp`, 0 is straight, 1 is like `Log`.
    Bend(f32),
}

impl Shape {
    pub const NAMED: [(Shape, &'static str); 5] = [
        (Shape::EqualPower, "Equal power"),
        (Shape::Linear, "Linear"),
        (Shape::SCurve, "S-curve"),
        (Shape::Log, "Fast start"),
        (Shape::Exp, "Slow start"),
    ];

    pub fn name(self) -> &'static str {
        Self::NAMED.iter().find(|n| n.0 == self).map_or("Custom", |n| n.1)
    }

    /// Level from 0 to 1 at `x` from 0 to 1.
    pub fn gain(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Shape::EqualPower => (x * std::f32::consts::FRAC_PI_2).sin(),
            Shape::Linear => x,
            Shape::SCurve => x * x * (3.0 - 2.0 * x),
            Shape::Log => bend(x, 1.0),
            Shape::Exp => bend(x, -1.0),
            Shape::Bend(b) => bend(x, b),
        }
    }
}

fn bend(x: f32, b: f32) -> f32 {
    x.powf(3f32.powf(-b.clamp(-1.5, 1.5)))
}

/// How a curve travels from one key to the next.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Travel {
    #[default]
    Linear,
    /// Stays until the next key.
    Hold,
    /// Control points as fractions of the segment, like CSS `cubic-bezier`.
    Bezier { x1: f32, y1: f32, x2: f32, y2: f32 },
}

impl Travel {
    pub const EASE: Travel = Travel::Bezier { x1: 0.4, y1: 0.0, x2: 0.6, y2: 1.0 };

    /// Progress from 0 to 1 at `x` from 0 to 1.
    pub fn at(self, x: f32) -> f32 {
        match self {
            Travel::Linear => x,
            Travel::Hold => 0.0,
            Travel::Bezier { x1, y1, x2, y2 } => {
                // With both x handles inside the segment, x(u) only ever rises.
                let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
                let f = |a: f32, b: f32, u: f32| {
                    let v = 1.0 - u;
                    3.0 * v * v * u * a + 3.0 * v * u * u * b + u * u * u
                };
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..22 {
                    let mid = (lo + hi) * 0.5;
                    if f(x1, x2, mid) < x { lo = mid } else { hi = mid }
                }
                f(y1, y2, (lo + hi) * 0.5)
            }
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub t: Time,
    pub v: f32,
    /// The way to the next key.
    #[serde(default)]
    pub travel: Travel,
}

/// Keys in time order. Empty means "no automation".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Curve {
    pub keys: Vec<Key>,
}

impl Curve {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The value at a time. The ends hold their value forever.
    pub fn at(&self, t: Time) -> Option<f32> {
        let first = self.keys.first()?;
        let i = self.keys.partition_point(|k| k.t <= t);
        if i == 0 {
            return Some(first.v);
        }
        let a = self.keys[i - 1];
        let Some(b) = self.keys.get(i) else { return Some(a.v) };
        let x = (t - a.t).0 as f64 / (b.t - a.t).0.max(1) as f64;
        Some(a.v + (b.v - a.v) * a.travel.at(x as f32))
    }

    /// Adds a key, or changes the one already at that time. Returns its index.
    pub fn insert(&mut self, t: Time, v: f32) -> usize {
        match self.keys.binary_search_by_key(&t, |k| k.t) {
            Ok(i) => {
                self.keys[i].v = v;
                i
            }
            Err(i) => {
                let travel = if i > 0 { self.keys[i - 1].travel } else { Travel::Linear };
                self.keys.insert(i, Key { t, v, travel });
                i
            }
        }
    }

    /// Moves a key, never past its neighbours.
    pub fn move_key(&mut self, i: usize, t: Time, v: f32) {
        if i >= self.keys.len() {
            return;
        }
        let lo = if i > 0 { self.keys[i - 1].t + Time(1) } else { Time(i64::MIN / 4) };
        let hi = self.keys.get(i + 1).map_or(Time::MAX, |k| k.t - Time(1));
        self.keys[i].t = Time(t.0.clamp(lo.0, hi.0.max(lo.0)));
        self.keys[i].v = v;
    }

    pub fn shift(&mut self, dt: Time) {
        for k in &mut self.keys {
            k.t += dt;
        }
    }

    /// Stretches times around zero.
    pub fn scale_time(&mut self, factor: f64) {
        for k in &mut self.keys {
            k.t = k.t.scale(factor);
        }
        self.keys.dedup_by_key(|k| k.t);
    }

    /// The part from `t` on, moved so `t` becomes zero, keeping its look.
    pub fn split_off(&mut self, t: Time) -> Curve {
        let Some(v) = self.at(t) else { return Curve::default() };
        let mut right = self.clone();
        right.insert(t, v);
        right.keys.retain(|k| k.t >= t);
        right.shift(-t);
        self.insert(t, v);
        self.keys.retain(|k| k.t <= t);
        right
    }

    /// Drops keys that change the curve by less than `tolerance`.
    pub fn simplify(&mut self, tolerance: f32) {
        fn keep(keys: &[Key], tol: f32, out: &mut Vec<Key>) {
            if keys.len() < 3 {
                return;
            }
            let (a, b) = (keys[0], keys[keys.len() - 1]);
            let span = (b.t - a.t).0.max(1) as f64;
            let (mut worst, mut at) = (0.0, 0);
            for (i, k) in keys.iter().enumerate().take(keys.len() - 1).skip(1) {
                let line = a.v + (b.v - a.v) * ((k.t - a.t).0 as f64 / span) as f32;
                let d = (k.v - line).abs();
                if d > worst {
                    (worst, at) = (d, i);
                }
            }
            if worst > tol {
                keep(&keys[..=at], tol, out);
                out.push(keys[at]);
                keep(&keys[at..], tol, out);
            }
        }
        if self.keys.len() < 3 {
            return;
        }
        let mut out = vec![self.keys[0]];
        keep(&self.keys, tolerance, &mut out);
        out.push(self.keys[self.keys.len() - 1]);
        self.keys = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn t(s: f64) -> Time {
        Time::from_secs(s)
    }

    #[test]
    fn shapes_start_silent_and_end_full() {
        for s in Shape::NAMED.map(|n| n.0).into_iter().chain([Shape::Bend(0.3)]) {
            assert!(s.gain(0.0).abs() < 1e-6 && (s.gain(1.0) - 1.0).abs() < 1e-6, "{s:?}");
            let mut last = 0.0;
            for i in 0..=100 {
                let g = s.gain(i as f32 / 100.0);
                assert!(g >= last - 1e-6, "{s:?} went down");
                last = g;
            }
        }
    }

    #[test]
    fn a_curve_passes_through_its_keys_and_holds_its_ends() {
        let mut c = Curve::default();
        assert_eq!(c.at(t(1.0)), None);
        c.insert(t(1.0), -6.0);
        c.insert(t(3.0), 0.0);
        c.insert(t(2.0), -12.0);
        assert_eq!(c.at(t(0.0)), Some(-6.0));
        assert_eq!(c.at(t(2.0)), Some(-12.0));
        assert_eq!(c.at(t(2.5)), Some(-6.0));
        assert_eq!(c.at(t(9.0)), Some(0.0));
        c.keys[0].travel = Travel::Hold;
        assert_eq!(c.at(t(1.9)), Some(-6.0));
    }

    #[test]
    fn splitting_keeps_the_straight_parts() {
        let mut c = Curve::default();
        c.insert(t(0.0), 0.0);
        c.insert(t(4.0), 8.0);
        let whole = c.clone();
        let right = c.split_off(t(1.0));
        for i in 0..40 {
            let x = i as f64 / 10.0;
            let got = if x < 1.0 { c.at(t(x)) } else { right.at(t(x - 1.0)) };
            assert!((got.unwrap() - whole.at(t(x)).unwrap()).abs() < 1e-4);
        }
    }

    proptest! {
        #[test]
        fn bezier_progress_never_goes_back(x1 in 0f32..1.0, x2 in 0f32..1.0) {
            let c = Travel::Bezier { x1, y1: 0.0, x2, y2: 1.0 };
            let mut last = -1e-3;
            for i in 0..=64 {
                let v = c.at(i as f32 / 64.0);
                prop_assert!(v >= last - 1e-3);
                last = v;
            }
            prop_assert!(c.at(0.0).abs() < 1e-3 && (c.at(1.0) - 1.0).abs() < 1e-3);
        }

        #[test]
        fn simplify_stays_within_tolerance(vals in prop::collection::vec(-20f32..6.0, 3..60)) {
            let mut c = Curve::default();
            for (i, v) in vals.iter().enumerate() { c.insert(t(i as f64 * 0.1), *v); }
            let full = c.clone();
            c.simplify(1.0);
            for k in &full.keys { prop_assert!((c.at(k.t).unwrap() - k.v).abs() <= 1.001); }
        }
    }
}
