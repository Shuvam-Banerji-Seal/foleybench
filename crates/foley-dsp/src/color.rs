//! Effects that add character, and small tools.

use crate::{Fx, Rng, Side, Smooth, Spec, Unit::*, choice, filter::*, gain, p, smooth_k};

/// Shapes a wave while avoiding most of the false tones that shaping makes:
/// it averages the shape between two samples instead of reading it at one.
#[derive(Copy, Clone, Default)]
struct Shaper {
    x: f64,
    f: f64,
}

#[derive(Copy, Clone, PartialEq)]
enum Shape {
    Soft,
    Hard,
    Fold,
}

impl Shape {
    fn at(self, x: f64) -> f64 {
        match self {
            Shape::Soft => x.tanh(),
            Shape::Hard => x.clamp(-1.0, 1.0),
            Shape::Fold => (x * std::f64::consts::FRAC_PI_2).sin(),
        }
    }
    /// The area under [`Self::at`].
    fn area(self, x: f64) -> f64 {
        match self {
            Shape::Soft => x.abs() + (-2.0 * x.abs()).exp().ln_1p() - std::f64::consts::LN_2,
            Shape::Hard => {
                if x.abs() <= 1.0 {
                    x * x / 2.0
                } else {
                    x.abs() - 0.5
                }
            }
            Shape::Fold => -(x * std::f64::consts::FRAC_PI_2).cos() * std::f64::consts::FRAC_2_PI,
        }
    }
}

impl Shaper {
    #[inline]
    fn next(&mut self, x: f32, s: Shape) -> f32 {
        let x = x as f64;
        let f = s.area(x);
        let d = x - self.x;
        let y = if d.abs() < 1e-4 { s.at((x + self.x) * 0.5) } else { (f - self.f) / d };
        (self.x, self.f) = (x, f);
        y as f32
    }
    fn restart(&mut self, s: Shape) {
        self.f = s.area(self.x);
    }
}

/// Runs something at four times the rate, so the false tones that shaping
/// makes can be filtered out before coming back down.
struct Over {
    h: Vec<f32>,
    x: [f32; Over::TAPS + 1],
    v: [f32; Over::TAPS * 4 + 4],
}

impl Over {
    /// Also the delay in samples: both filters are symmetric.
    const TAPS: usize = 24;

    fn new() -> Self {
        let n = Self::TAPS * 4 + 1;
        let mid = (n / 2) as f64;
        let mut h: Vec<f64> = (0..n)
            .map(|i| {
                let d = i as f64 - mid;
                let s = if d == 0.0 { 0.25 } else { (std::f64::consts::PI * d * 0.25).sin() / (std::f64::consts::PI * d) };
                let w = 0.42
                    + 0.5 * (std::f64::consts::PI * d / (mid + 1.0)).cos()
                    + 0.08 * (2.0 * std::f64::consts::PI * d / (mid + 1.0)).cos();
                s * w
            })
            .collect();
        let sum: f64 = h.iter().sum();
        h.iter_mut().for_each(|v| *v /= sum);
        Over { h: h.into_iter().map(|v| v as f32).collect(), x: [0.0; Self::TAPS + 1], v: [0.0; Self::TAPS * 4 + 4] }
    }

    #[inline]
    fn next(&mut self, x: f32, mut f: impl FnMut(f32) -> f32) -> f32 {
        self.x.copy_within(..Self::TAPS, 1);
        self.x[0] = x;
        self.v.copy_within(..Self::TAPS * 4, 4);
        for p in 0..4 {
            let up: f32 = self.h.iter().skip(p).step_by(4).zip(&self.x).map(|(h, x)| h * x).sum();
            // The newest value sits first; p = 0 is the oldest of the four.
            self.v[3 - p] = f(up * 4.0);
        }
        self.h.iter().zip(&self.v[3..]).map(|(h, v)| h * v).sum()
    }

    fn clear(&mut self, rest: f32) {
        self.x.fill(0.0);
        self.v.fill(rest);
    }
}

struct Saturate {
    rate: f32,
    k: f32,
    shape: Shape,
    drive: Smooth,
    bias: Smooth,
    tone: f32,
    out: Smooth,
    s: [Shaper; 2],
    over: [Over; 2],
    lp: [Pole; 2],
    dc: [Pole; 2],
}

fn saturate_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Saturate {
        rate,
        k: smooth_k(15.0, rate),
        shape: Shape::Soft,
        drive: Smooth::new(1.0),
        bias: Smooth::new(0.0),
        tone: 20000.0,
        out: Smooth::new(1.0),
        s: Default::default(),
        over: [Over::new(), Over::new()],
        lp: Default::default(),
        dc: Default::default(),
    })
}

impl Fx for Saturate {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => {
                self.shape = [Shape::Soft, Shape::Hard, Shape::Fold][(v as usize).min(2)];
                self.s.iter_mut().for_each(|s| s.restart(self.shape));
            }
            1 => self.drive.set(gain(v)),
            2 => self.bias.set(v),
            3 => self.tone = v,
            _ => self.out.set(gain(v)),
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let (tone, dc) = (pole_k(self.tone, self.rate), pole_k(8.0, self.rate));
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (d, bias, out) = (self.drive.next(self.k), self.bias.next(self.k), self.out.next(self.k));
            // Turn down as drive goes up, so louder does not pass for better.
            let level = out / d.powf(0.65).max(0.5);
            for (ch, x) in [a, b].into_iter().enumerate() {
                let (s, shape) = (&mut self.s[ch], self.shape);
                let mut y = self.over[ch].next(*x * d, |v| s.next(v + bias, shape));
                if self.tone < 19900.0 {
                    y = self.lp[ch].low(y, tone);
                }
                if bias != 0.0 || self.dc[ch].low(0.0, 0.0) != 0.0 {
                    y -= self.dc[ch].low(y, dc);
                }
                *x = y * level;
            }
        }
    }
    fn reset(&mut self) {
        [&mut self.drive, &mut self.bias, &mut self.out].into_iter().for_each(|v| v.jump());
        self.s = Default::default();
        let shape = self.shape;
        for s in &mut self.s {
            s.x = self.bias.value() as f64;
            s.restart(shape);
        }
        self.lp = Default::default();
        let rest = shape.at(self.bias.value() as f64) as f32;
        self.over.iter_mut().for_each(|o| o.clear(rest));
        self.dc = Default::default();
        self.dc.iter_mut().for_each(|d| {
            d.low(rest, 1.0);
        });
    }
    fn latency(&self) -> usize {
        Over::TAPS
    }
}

struct Crush {
    rate: f32,
    bits: Smooth,
    hz: Smooth,
    phase: f32,
    held: [f32; 2],
    k: f32,
}

fn crush_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Crush { rate, bits: Smooth::new(16.0), hz: Smooth::new(rate), phase: 1.0, held: [0.0; 2], k: smooth_k(20.0, rate) })
}

impl Fx for Crush {
    fn set(&mut self, i: usize, v: f32) {
        if i == 0 { self.bits.set(v) } else { self.hz.set(v) }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let steps = 2f32.powf(self.bits.skip(l.len(), self.k) - 1.0);
        let step = (self.hz.skip(l.len(), self.k) / self.rate).min(1.0);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            self.phase += step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
                self.held = [(*a * steps).round() / steps, (*b * steps).round() / steps];
            }
            (*a, *b) = (self.held[0], self.held[1]);
        }
    }
    fn reset(&mut self) {
        self.bits.jump();
        self.hz.jump();
        self.phase = 1.0;
        self.held = [0.0; 2];
    }
}

/// Makes sound come out of something: a phone, a radio, another room.
struct Speaker {
    rate: f32,
    kind: usize,
    drive: Smooth,
    noise: f32,
    k: f32,
    c: [Coef; 5],
    s: [[Svf; 5]; 2],
    shaper: [Shaper; 2],
    env: Pole,
    rng: Rng,
}

/// High-pass, low-pass, bump frequency, bump gain, drive, mono.
const SPEAKERS: [(f32, f32, f32, f32, f32, bool); 7] = [
    (300.0, 3400.0, 1800.0, 5.0, 2.0, true),
    (180.0, 5200.0, 2400.0, 4.0, 1.5, true),
    (420.0, 9000.0, 2900.0, 3.0, 1.0, true),
    (500.0, 4200.0, 1500.0, 9.0, 5.0, true),
    (20.0, 420.0, 140.0, 3.0, 1.0, false),
    (250.0, 13000.0, 1000.0, 2.0, 1.0, false),
    (60.0, 900.0, 300.0, 4.0, 1.0, false),
];

fn speaker_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Speaker {
        rate,
        kind: 0,
        drive: Smooth::new(1.0),
        noise: 0.0,
        k: smooth_k(15.0, rate),
        c: Default::default(),
        s: Default::default(),
        shaper: Default::default(),
        env: Pole::default(),
        rng: Rng::new(11),
    })
}

impl Fx for Speaker {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => {
                self.kind = (v as usize).min(SPEAKERS.len() - 1);
                let (hp, lp, f, g, ..) = SPEAKERS[self.kind];
                let r = self.rate;
                self.c = [
                    Coef::new(Kind::HighPass, hp, 0.9, 0.0, r),
                    Coef::new(Kind::LowPass, lp, 0.6, 0.0, r),
                    Coef::new(Kind::LowPass, lp, 1.2, 0.0, r),
                    Coef::new(Kind::Bell, f, 1.2, g, r),
                    Coef::new(Kind::HighPass, hp, 0.7, 0.0, r),
                ];
            }
            1 => self.drive.set(gain(v)),
            _ => self.noise = v,
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let (.., drive, mono) = SPEAKERS[self.kind];
        let slow = pole_k(6.0, self.rate);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if mono {
                let m = (*a + *b) * 0.5;
                (*a, *b) = (m, m);
            }
            // Hiss follows the sound, so silence stays silent.
            let level = self.env.low(a.abs().max(b.abs()), slow);
            let hiss = self.rng.both() * self.noise * level * 0.6;
            let d = self.drive.next(self.k) * drive;
            for (ch, x) in [a, b].into_iter().enumerate() {
                let mut y = *x + hiss;
                y = self.s[ch][0].next(&self.c[0], y);
                y = self.shaper[ch].next(y * d, Shape::Soft) / d.powf(0.8);
                for n in 1..5 {
                    y = self.s[ch][n].next(&self.c[n], y);
                }
                *x = y;
            }
        }
    }
    fn reset(&mut self) {
        self.drive.jump();
        self.s = Default::default();
        self.shaper = Default::default();
        self.env = Pole::default();
    }
}

struct Gain {
    k: f32,
    g: Smooth,
    pan: Smooth,
    /// left from left, left from right, right from left, right from right.
    m: [Smooth; 4],
    route: usize,
    flip: f32,
}

fn gain_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Gain { k: smooth_k(10.0, rate), g: Smooth::new(1.0), pan: Smooth::new(0.0), m: Default::default(), route: 0, flip: 0.0 })
}

impl Fx for Gain {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.g.set(if v <= -60.0 { 0.0 } else { gain(v) }),
            1 => self.pan.set(v),
            2 => self.route = v as usize,
            _ => self.flip = v,
        }
        let m = [[1.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5, 0.5], [1.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 1.0], [0.0, 1.0, 1.0, 0.0]]
            [self.route.min(4)];
        let sign = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)][(self.flip as usize).min(3)];
        for (n, s) in self.m.iter_mut().enumerate() {
            s.set(m[n] * if n < 2 { sign.0 } else { sign.1 });
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (g, pan) = (self.g.next(self.k), self.pan.next(self.k));
            let [ll, lr, rl, rr] = [0, 1, 2, 3].map(|n| self.m[n].next(self.k));
            let (x, y) = (*a * ll + *b * lr, *a * rl + *b * rr);
            (*a, *b) = (x * g * (1.0 - pan.max(0.0)), y * g * (1.0 + pan.min(0.0)));
        }
    }
    fn reset(&mut self) {
        self.g.jump();
        self.pan.jump();
        self.m.iter_mut().for_each(|m| m.jump());
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "saturate",
            name: "Saturation",
            group: "Character",
            help: "Warmth to heavy distortion. Loudness stays about the same.",
            params: vec![
                choice("type", "Type", &["Soft", "Hard", "Fold"], 0),
                p("drive", "Drive", 0.0, 48.0, 6.0, Db),
                p("bias", "Unevenness", 0.0, 0.9, 0.0, Percent),
                p("tone", "Tone", 1000.0, 20000.0, 20000.0, Hz).log(),
                p("out", "Output", -24.0, 12.0, 0.0, Db),
            ],
            presets: &[
                ("Tape", &[("drive", 8.0), ("bias", 0.1), ("tone", 12000.0)]),
                ("Tube", &[("drive", 12.0), ("bias", 0.45)]),
                ("Fuzz", &[("type", 1.0), ("drive", 36.0), ("tone", 6000.0)]),
                ("Alien metal", &[("type", 2.0), ("drive", 20.0)]),
            ],
            side: false,
            make: crate::Make::Own(saturate_new),
        },
        Spec {
            kind: "crush",
            name: "Bit crusher",
            group: "Character",
            help: "Old game consoles and broken electronics.",
            params: vec![p("bits", "Depth", 1.0, 16.0, 10.0, Bits), p("rate", "Rate", 200.0, 48000.0, 16000.0, Hz).log()],
            presets: &[("8-bit console", &[("bits", 6.0), ("rate", 11025.0)]), ("Broken", &[("bits", 3.0), ("rate", 2400.0)])],
            side: false,
            make: crate::Make::Own(crush_new),
        },
        Spec {
            kind: "speaker",
            name: "Through a speaker",
            group: "Character",
            help: "Phones, radios, megaphones, and sound from the next room.",
            params: vec![
                choice("type", "Type", &["Telephone", "Radio", "Phone speaker", "Megaphone", "Next room", "Laptop", "Under water"], 0),
                p("drive", "Drive", 0.0, 24.0, 0.0, Db),
                p("noise", "Hiss", 0.0, 1.0, 0.0, Percent),
            ],
            presets: &[
                ("Old radio", &[("type", 1.0), ("drive", 9.0), ("noise", 0.35)]),
                ("Police megaphone", &[("type", 3.0), ("drive", 8.0)]),
            ],
            side: false,
            make: crate::Make::Own(speaker_new),
        },
        Spec {
            kind: "gain",
            name: "Gain and channels",
            group: "Tools",
            help: "Level, balance, mono, swapped sides and polarity.",
            params: vec![
                p("gain", "Gain", -60.0, 24.0, 0.0, Db),
                p("pan", "Balance", -1.0, 1.0, 0.0, None),
                choice("route", "Channels", &["Stereo", "Mono", "Left only", "Right only", "Swapped"], 0),
                choice("flip", "Flip polarity", &["Off", "Left", "Right", "Both"], 0),
            ],
            presets: &[("Mono", &[("route", 1.0)])],
            side: false,
            make: crate::Make::Own(gain_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, test::*};

    /// Level of one frequency, by correlation.
    fn tone(x: &[f32], hz: f32) -> f32 {
        let (mut s, mut c) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let a = i as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64;
            s += *v as f64 * a.sin();
            c += *v as f64 * a.cos();
        }
        ((s * s + c * c).sqrt() * 2.0 / x.len() as f64) as f32
    }

    #[test]
    fn saturation_adds_harmonics_and_few_false_tones() {
        let mut fx = make("saturate", &[("drive", 18.0)]);
        let mut l = sine(5000.0, 0.5, 48000);
        let mut r = l.clone();
        run(&mut *fx, &mut l, &mut r, 64);
        let (base, third) = (tone(&l[4800..], 5000.0), tone(&l[4800..], 15000.0));
        assert!(db(third / base) > -25.0, "no harmonics");
        // The 7th harmonic, at 35 kHz, would fold back to 13 kHz.
        assert!(db(tone(&l[4800..], 13000.0) / base) < -60.0, "{}", db(tone(&l[4800..], 13000.0) / base));
        assert!(db(rms(&l) / rms(&sine(5000.0, 0.5, 48000))).abs() < 7.0);
    }

    #[test]
    fn the_shape_areas_match_their_shapes() {
        for s in [Shape::Soft, Shape::Hard, Shape::Fold] {
            for x in [-3.0, -0.7, 0.2, 1.4] {
                let slope = (s.area(x + 1e-5) - s.area(x - 1e-5)) / 2e-5;
                assert!((slope - s.at(x)).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_telephone_sounds_like_one() {
        assert!(response("speaker", &[], 80.0) < -20.0);
        assert!(response("speaker", &[], 1500.0) > -3.0);
        assert!(response("speaker", &[], 9000.0) < -20.0);
    }

    #[test]
    fn channels_can_be_rearranged() {
        let get = |set: &[(&str, f32)]| {
            let mut fx = make("gain", set);
            let (mut l, mut r) = (vec![0.5; 64], vec![0.1; 64]);
            fx.run(&mut l, &mut r, Option::None);
            (l[60], r[60])
        };
        assert_eq!(get(&[("route", 4.0)]), (0.1, 0.5));
        assert_eq!(get(&[("flip", 1.0)]), (-0.5, 0.1));
        let m = get(&[("route", 1.0)]);
        assert!((m.0 - 0.3).abs() < 1e-6 && m.0 == m.1);
        assert_eq!(get(&[("gain", -60.0)]), (0.0, 0.0));
    }
}
