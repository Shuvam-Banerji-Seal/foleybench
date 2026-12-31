//! Filters and equalisers.
//!
//! The filter is Andrew Simper's state-variable form, which stays stable while
//! its frequency moves.

use crate::{Fx, Param, Side, Smooth, Spec, Unit::*, choice, gain, p, smooth_k};
use std::f32::consts::PI;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Off,
    Bell,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
    Notch,
    BandPass,
    AllPass,
}

pub const EQ_KINDS: [Kind; 7] = [Kind::Off, Kind::Bell, Kind::LowShelf, Kind::HighShelf, Kind::HighPass, Kind::LowPass, Kind::Notch];

/// Filter settings, ready to run.
#[derive(Copy, Clone, Debug, Default)]
pub struct Coef {
    g: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    m: [f32; 3],
}

impl Coef {
    pub fn new(kind: Kind, hz: f32, q: f32, db: f32, rate: f32) -> Self {
        let mut g = (PI * (hz / rate).clamp(1e-5, 0.49)).tan();
        let q = q.max(0.05);
        let a = 10f32.powf(db / 40.0);
        let mut k = 1.0 / q;
        let m = match kind {
            Kind::Off => [1.0, 0.0, 0.0],
            Kind::Bell => {
                k = 1.0 / (q * a);
                [1.0, k * (a * a - 1.0), 0.0]
            }
            Kind::LowShelf => {
                g /= a.sqrt();
                [1.0, k * (a - 1.0), a * a - 1.0]
            }
            Kind::HighShelf => {
                g *= a.sqrt();
                [a * a, k * (1.0 - a) * a, 1.0 - a * a]
            }
            Kind::HighPass => [1.0, -k, -1.0],
            Kind::LowPass => [0.0, 0.0, 1.0],
            Kind::Notch => [1.0, -k, 0.0],
            Kind::BandPass => [0.0, k, 0.0],
            Kind::AllPass => [1.0, -2.0 * k, 0.0],
        };
        let a1 = 1.0 / (1.0 + g * (g + k));
        Coef { g, k, a1, a2: g * a1, a3: g * g * a1, m }
    }

    /// Level at a frequency, for drawing the curve.
    pub fn level(&self, hz: f32, rate: f32) -> f32 {
        // s = j*w, so s*s = -w*w.
        let w = (PI * (hz / rate).min(0.4999)).tan() / self.g;
        let (dr, di) = (1.0 - w * w, self.k * w);
        let (nr, ni) = (self.m[0] * dr + self.m[2], self.m[0] * di + self.m[1] * w);
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-20)).sqrt()
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct Svf {
    s1: f32,
    s2: f32,
}

impl Svf {
    /// Fills it with nonsense, to test what happens then.
    #[doc(hidden)]
    pub fn break_it(&mut self) {
        self.s1 = f32::NAN;
    }
    #[inline]
    pub fn next(&mut self, c: &Coef, x: f32) -> f32 {
        let v3 = x - self.s2;
        let v1 = c.a1 * self.s1 + c.a2 * v3;
        let v2 = self.s2 + c.a2 * self.s1 + c.a3 * v3;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        c.m[0] * x + c.m[1] * v1 + c.m[2] * v2
    }
}

/// One pole, for simple smoothing and damping.
#[derive(Copy, Clone, Debug, Default)]
pub struct Pole(f32);

impl Pole {
    #[inline]
    pub fn low(&mut self, x: f32, k: f32) -> f32 {
        self.0 += (x - self.0) * k;
        self.0
    }
}

/// The amount per sample for [`Pole`] to cut at a frequency.
pub fn pole_k(hz: f32, rate: f32) -> f32 {
    1.0 - (-2.0 * PI * (hz / rate).min(0.49)).exp()
}

const BANDS: usize = 8;

/// Settings of one equaliser band.
#[derive(Copy, Clone)]
struct Band {
    kind: Kind,
    /// Frequency as octaves, so sweeps feel even.
    f: Smooth,
    g: Smooth,
    q: Smooth,
    c: Coef,
    s: [Svf; 2],
}

struct Eq {
    rate: f32,
    k: f32,
    bands: [Band; BANDS],
    out: Smooth,
}

fn eq_new(rate: f32) -> Box<dyn Fx> {
    let b = Band {
        kind: Kind::Off,
        f: Smooth::new(10.0),
        g: Smooth::new(0.0),
        q: Smooth::new(1.0),
        c: Coef::new(Kind::Off, 1000.0, 1.0, 0.0, rate),
        s: [Svf::default(); 2],
    };
    Box::new(Eq { rate, k: smooth_k(15.0, rate), bands: [b; BANDS], out: Smooth::new(1.0) })
}

impl Fx for Eq {
    fn set(&mut self, i: usize, v: f32) {
        if i == BANDS * 4 {
            self.out.set(gain(v));
            return;
        }
        let Some(b) = self.bands.get_mut(i / 4) else { return };
        match i % 4 {
            0 => {
                let kind = EQ_KINDS[(v.round().max(0.0) as usize).min(EQ_KINDS.len() - 1)];
                if kind != b.kind {
                    if b.kind == Kind::Off {
                        b.s = Default::default();
                    }
                    b.kind = kind;
                    b.c = Coef::new(kind, b.f.value().exp2(), b.q.value(), b.g.value(), self.rate);
                }
            }
            1 => b.f.set(v.max(1.0).log2()),
            2 => b.g.set(v),
            _ => b.q.set(v),
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for b in &mut self.bands {
            if b.kind == Kind::Off {
                b.f.jump();
                b.g.jump();
                b.q.jump();
                continue;
            }
            // Short steps while something moves, one step when nothing does.
            let still = b.f.value() == b.f.target() && b.g.value() == b.g.target() && b.q.value() == b.q.target();
            let step = if still { l.len().max(1) } else { 8 };
            for (l, r) in l.chunks_mut(step).zip(r.chunks_mut(step)) {
                if !still {
                    let now = (b.f.skip(l.len(), self.k), b.g.skip(l.len(), self.k), b.q.skip(l.len(), self.k));
                    b.c = Coef::new(b.kind, now.0.exp2(), now.2, now.1, self.rate);
                }
                for (ch, s) in [l, r].into_iter().zip(&mut b.s) {
                    for x in ch.iter_mut() {
                        *x = s.next(&b.c, *x);
                    }
                }
            }
        }
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let g = self.out.next(self.k);
            *a *= g;
            *b *= g;
        }
    }
    fn reset(&mut self) {
        self.out.jump();
        for b in &mut self.bands {
            b.f.jump();
            b.g.jump();
            b.q.jump();
            b.s = Default::default();
            b.c = Coef::new(b.kind, b.f.value().exp2(), b.q.value(), b.g.value(), self.rate);
        }
    }
}

/// The curve an equaliser draws, in decibels.
pub fn eq_curve(value: impl Fn(&str) -> f32, hz: f32, rate: f32) -> f32 {
    let mut level = gain(value("out"));
    for i in 0..BANDS {
        let kind = EQ_KINDS[(value(EQ_IDS[i * 4]).round().max(0.0) as usize).min(EQ_KINDS.len() - 1)];
        if kind != Kind::Off {
            level *= Coef::new(kind, value(EQ_IDS[i * 4 + 1]), value(EQ_IDS[i * 4 + 3]), value(EQ_IDS[i * 4 + 2]), rate).level(hz, rate);
        }
    }
    crate::db(level)
}

pub const EQ_IDS: [&str; BANDS * 4] = [
    "t1", "f1", "g1", "q1", "t2", "f2", "g2", "q2", "t3", "f3", "g3", "q3", "t4", "f4", "g4", "q4", "t5", "f5", "g5", "q5", "t6", "f6",
    "g6", "q6", "t7", "f7", "g7", "q7", "t8", "f8", "g8", "q8",
];

fn eq_params() -> Vec<Param> {
    const TYPES: &[&str] = &["Off", "Bell", "Low shelf", "High shelf", "High-pass", "Low-pass", "Notch"];
    let at = [30.0, 90.0, 250.0, 700.0, 1800.0, 4500.0, 9000.0, 18000.0];
    let kind = [0, 2, 1, 1, 1, 1, 3, 0];
    let mut v = vec![];
    for i in 0..BANDS {
        let q = if matches!(kind[i], 2 | 3) || i == 0 || i == 7 { 0.71 } else { 1.0 };
        v.push(choice(EQ_IDS[i * 4], "Type", TYPES, kind[i]));
        v.push(p(EQ_IDS[i * 4 + 1], "Frequency", 20.0, 20000.0, at[i], Hz).log());
        v.push(p(EQ_IDS[i * 4 + 2], "Gain", -24.0, 24.0, 0.0, Db));
        v.push(p(EQ_IDS[i * 4 + 3], "Width (Q)", 0.1, 18.0, q, None).log());
    }
    v.push(p("out", "Output", -24.0, 24.0, 0.0, Db));
    v
}

struct Filter {
    rate: f32,
    k: f32,
    kind: Kind,
    f: Smooth,
    q: Smooth,
    stages: usize,
    c: [Coef; 4],
    s: [[Svf; 4]; 2],
}

/// Q of each stage so the whole chain is a Butterworth filter.
fn stage_q(stages: usize, i: usize, res: f32) -> f32 {
    let n = stages as f32 * 2.0;
    let q = 1.0 / (2.0 * ((2.0 * i as f32 + 1.0) * PI / (2.0 * n)).cos());
    // Resonance belongs to the sharpest stage only.
    if i + 1 == stages { q * res } else { q }
}

impl Filter {
    fn update(&mut self) {
        for i in 0..self.stages {
            let q = if self.kind == Kind::BandPass || self.kind == Kind::Notch {
                self.q.value()
            } else {
                stage_q(self.stages, i, self.q.value())
            };
            self.c[i] = Coef::new(self.kind, self.f.value().exp2(), q, 0.0, self.rate);
        }
    }
}

fn filter_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Filter {
        rate,
        k: smooth_k(12.0, rate),
        kind: Kind::LowPass,
        f: Smooth::new(10.0),
        q: Smooth::new(1.0),
        stages: 2,
        c: Default::default(),
        s: Default::default(),
    })
}

impl Fx for Filter {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.kind = [Kind::LowPass, Kind::HighPass, Kind::BandPass, Kind::Notch][(v as usize).min(3)],
            1 => self.f.set(v.max(1.0).log2()),
            2 => self.q.set(v),
            _ => self.stages = [1, 2, 4][(v as usize).min(2)],
        }
        self.update();
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        // Short steps keep fast sweeps smooth.
        for (l, r) in l.chunks_mut(16).zip(r.chunks_mut(16)) {
            self.f.skip(l.len(), self.k);
            self.q.skip(l.len(), self.k);
            self.update();
            for (ch, s) in [l, r].into_iter().zip(&mut self.s) {
                for x in ch.iter_mut() {
                    for i in 0..self.stages {
                        *x = s[i].next(&self.c[i], *x);
                    }
                }
            }
        }
    }
    fn reset(&mut self) {
        self.f.jump();
        self.q.jump();
        self.s = Default::default();
        self.update();
    }
}

struct Tone {
    rate: f32,
    k: f32,
    v: [Smooth; 3],
    c: [Coef; 4],
    s: [[Svf; 4]; 2],
}

fn tone_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Tone { rate, k: smooth_k(15.0, rate), v: Default::default(), c: Default::default(), s: Default::default() })
}

impl Tone {
    fn update(&mut self) {
        let [bass, treble, tilt] = self.v.map(|v| v.value());
        self.c = [
            Coef::new(Kind::LowShelf, 120.0, 0.6, bass, self.rate),
            Coef::new(Kind::HighShelf, 6000.0, 0.6, treble, self.rate),
            Coef::new(Kind::LowShelf, 700.0, 0.4, -tilt, self.rate),
            Coef::new(Kind::HighShelf, 700.0, 0.4, tilt, self.rate),
        ];
    }
}

impl Fx for Tone {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(2)].set(v);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        // Short steps while something moves, one step when nothing does.
        let still = self.v.iter().all(|v| v.value() == v.target());
        let step = if still { l.len().max(1) } else { 8 };
        for (l, r) in l.chunks_mut(step).zip(r.chunks_mut(step)) {
            if !still {
                for v in &mut self.v {
                    v.skip(l.len(), self.k);
                }
                self.update();
            }
            for (ch, s) in [l, r].into_iter().zip(&mut self.s) {
                for x in ch.iter_mut() {
                    for (s, c) in s.iter_mut().zip(&self.c) {
                        *x = s.next(c, *x);
                    }
                }
            }
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        self.s = Default::default();
        self.update();
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "eq",
            name: "Equaliser",
            group: "Tone",
            help: "Eight bands to shape tone. Drag the points on the curve.",
            params: eq_params(),
            presets: &[
                ("Clear voice", &[("t1", 4.0), ("f1", 80.0), ("g3", -3.0), ("f3", 300.0), ("g6", 3.0), ("f6", 4000.0), ("g7", 2.0)]),
                ("Less mud", &[("g3", -4.0), ("f3", 280.0), ("q3", 0.8)]),
                ("Weight for impacts", &[("g2", 6.0), ("f2", 70.0), ("g3", -3.0), ("f3", 350.0)]),
                ("Air", &[("g7", 4.0), ("f7", 11000.0)]),
                ("Make room for a voice", &[("g4", -3.0), ("f4", 1000.0), ("g5", -4.0), ("f5", 2500.0), ("q5", 0.7)]),
            ],
            side: false,
            make: crate::Make::Own(eq_new),
        },
        Spec {
            kind: "filter",
            name: "Filter",
            group: "Tone",
            help: "A steep filter made for sweeps. Automate the cutoff.",
            params: vec![
                choice("type", "Type", &["Low-pass", "High-pass", "Band-pass", "Notch"], 0),
                p("cutoff", "Cutoff", 20.0, 20000.0, 20000.0, Hz).log(),
                p("res", "Resonance", 0.7, 12.0, 1.0, None).log(),
                choice("slope", "Slope", &["12 dB", "24 dB", "48 dB"], 1),
            ],
            presets: &[
                ("Behind a door", &[("type", 0.0), ("cutoff", 500.0)]),
                ("Remove rumble", &[("type", 1.0), ("cutoff", 80.0)]),
                ("Whistling sweep", &[("type", 2.0), ("cutoff", 1500.0), ("res", 6.0)]),
            ],
            side: false,
            make: crate::Make::Own(filter_new),
        },
        Spec {
            kind: "tone",
            name: "Bass, treble, tilt",
            group: "Tone",
            help: "Quick tone changes without thinking in frequencies.",
            params: vec![
                p("bass", "Bass", -15.0, 15.0, 0.0, Db),
                p("treble", "Treble", -15.0, 15.0, 0.0, Db),
                p("tilt", "Darker / brighter", -9.0, 9.0, 0.0, Db),
            ],
            presets: &[("Warmer", &[("tilt", -3.0)]), ("Brighter", &[("tilt", 3.0)]), ("Smile", &[("bass", 4.0), ("treble", 4.0)])],
            side: false,
            make: crate::Make::Own(tone_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::test::*;

    #[test]
    fn eq_matches_its_drawn_curve() {
        let set = [
            ("t1", 4.0),
            ("f1", 100.0),
            ("g3", 9.0),
            ("f3", 400.0),
            ("g5", -12.0),
            ("f5", 3000.0),
            ("q5", 4.0),
            ("g7", 6.0),
            ("out", -2.0),
        ];
        let s = crate::spec("eq").unwrap();
        let value = |id: &str| set.iter().find(|x| x.0 == id).map_or(s.params[s.index(id).unwrap()].default, |x| x.1);
        for hz in [40.0, 100.0, 400.0, 1000.0, 3000.0, 9000.0, 15000.0] {
            let (got, want) = (response("eq", &set, hz), super::eq_curve(value, hz, RATE));
            assert!((got - want).abs() < 0.1, "{hz} Hz: measured {got}, drawn {want}");
        }
        assert!((response("eq", &[("g3", 9.0), ("f3", 400.0), ("q3", 2.0)], 400.0) - 9.0).abs() < 0.05);
    }

    #[test]
    fn filters_cut_where_they_should() {
        for (slope, per_octave) in [(0.0, 12.0), (1.0, 24.0), (2.0, 48.0)] {
            let low = |hz| response("filter", &[("cutoff", 1000.0), ("slope", slope)], hz);
            assert!((low(1000.0) + 3.0).abs() < 0.1, "corner {}", low(1000.0));
            assert!(low(100.0).abs() < 0.1);
            assert!((low(2000.0) + per_octave).abs() < 1.5, "slope {}", low(2000.0));
        }
        assert!(response("filter", &[("type", 1.0), ("cutoff", 1000.0)], 250.0) < -45.0);
    }

    #[test]
    fn tone_controls_do_what_they_say() {
        assert!((response("tone", &[("bass", 6.0)], 25.0) - 6.0).abs() < 0.6);
        assert!((response("tone", &[("treble", -9.0)], 18000.0) + 9.0).abs() < 0.8);
        assert!(response("tone", &[("tilt", 6.0)], 50.0) < -4.0 && response("tone", &[("tilt", 6.0)], 12000.0) > 4.0);
    }
}
