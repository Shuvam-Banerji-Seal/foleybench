//! Effects that move: chorus, flanger, phaser, tremolo, ring modulator, pitch.

use crate::{Fx, Line, Side, Smooth, Spec, Unit::*, choice, filter::*, p, smooth_k};
use signalsmith_stretch::Stretch;
use std::f32::consts::{PI, TAU};

/// Chorus and flanger are the same thing at different delays.
struct Chorus<const FLANGE: bool> {
    rate: f32,
    v: [Smooth; 4],
    k: f32,
    phase: f32,
    line: [Line; 2],
    last: [f32; 2],
}

fn chorus_new<const F: bool>(rate: f32) -> Box<dyn Fx> {
    let n = (rate * 0.06) as usize;
    Box::new(Chorus::<F> {
        rate,
        v: Default::default(),
        k: smooth_k(30.0, rate),
        phase: 0.0,
        line: [Line::new(n), Line::new(n)],
        last: [0.0; 2],
    })
}

impl<const F: bool> Fx for Chorus<F> {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(3)].set(v);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let ms = self.rate * 0.001;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let [hz, depth, back, spread] = [0, 1, 2, 3].map(|i| self.v[i].next(self.k));
            self.phase = (self.phase + hz / self.rate).fract();
            for (ch, x) in [a, b].into_iter().enumerate() {
                let dry = *x;
                self.line[ch].push(dry + self.last[ch] * back);
                let turn = |n: f32| ((self.phase + n + ch as f32 * spread * 0.25) * TAU).sin();
                let wet = if F {
                    self.line[ch].read((0.4 + depth * 3.0 * (1.0 + turn(0.0))) * ms)
                } else {
                    // Three voices, each a third of a turn apart.
                    (0..3).map(|n| self.line[ch].read((14.0 + n as f32 * 4.0 + depth * 4.5 * turn(n as f32 / 3.0)) * ms)).sum::<f32>() * 0.5
                };
                self.last[ch] = wet;
                *x = (dry + wet) * 0.707;
            }
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        self.line.iter_mut().for_each(|l| l.clear());
        self.last = [0.0; 2];
        self.phase = 0.0;
    }
    fn tail(&self) -> f32 {
        if self.v[2].target().abs() > 0.5 { 0.5 } else { 0.06 }
    }
}

struct Phaser {
    rate: f32,
    v: [Smooth; 4],
    k: f32,
    phase: f32,
    s: [[Svf; 4]; 2],
    last: [f32; 2],
}

fn phaser_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Phaser { rate, v: Default::default(), k: smooth_k(30.0, rate), phase: 0.0, s: Default::default(), last: [0.0; 2] })
}

impl Fx for Phaser {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(3)].set(v);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (l, r) in l.chunks_mut(8).zip(r.chunks_mut(8)) {
            let n = l.len();
            let [hz, depth, back, centre] = [0, 1, 2, 3].map(|i| self.v[i].skip(n, self.k));
            self.phase = (self.phase + hz * n as f32 / self.rate).fract();
            for (ch, buf) in [l, r].into_iter().enumerate() {
                let turn = ((self.phase + ch as f32 * 0.25) * TAU).sin();
                let c = Coef::new(Kind::AllPass, centre * (turn * depth * 1.8).exp2(), 0.6, 0.0, self.rate);
                for x in buf {
                    let mut y = *x + self.last[ch] * back;
                    for s in &mut self.s[ch] {
                        y = s.next(&c, y);
                    }
                    self.last[ch] = y;
                    *x = (*x + y) * 0.6;
                }
            }
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        self.s = Default::default();
        self.last = [0.0; 2];
        self.phase = 0.0;
    }
}

struct Tremolo {
    rate: f32,
    v: [Smooth; 3],
    kind: usize,
    sync: usize,
    bpm: f32,
    k: f32,
    phase: f32,
    soft: Pole,
}

const TREM_SYNC: [f32; 6] = [0.0, 2.0, 1.0, 0.5, 0.25, 0.125];

fn tremolo_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Tremolo {
        rate,
        v: Default::default(),
        kind: 0,
        sync: 0,
        bpm: 120.0,
        k: smooth_k(20.0, rate),
        phase: 0.0,
        soft: Pole::default(),
    })
}

impl Fx for Tremolo {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0..3 => self.v[i].set(v),
            3 => self.kind = v as usize,
            _ => self.sync = (v as usize).min(5),
        }
    }
    fn tempo(&mut self, bpm: f32) {
        self.bpm = bpm.max(10.0);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let soft = pole_k(300.0, self.rate);
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let [hz, depth, pan] = [0, 1, 2].map(|i| self.v[i].next(self.k));
            let hz = if self.sync > 0 { self.bpm / 60.0 / TREM_SYNC[self.sync] } else { hz };
            self.phase = (self.phase + hz / self.rate).fract();
            let x = self.phase;
            let raw = match self.kind {
                0 => (x * TAU).sin(),
                1 => 1.0 - 4.0 * (x - 0.5).abs(),
                2 => {
                    if x < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                _ => 1.0 - 2.0 * x,
            };
            let w = self.soft.low(raw, soft);
            // Between everything together and side to side.
            *a *= 1.0 - depth * (0.5 + 0.5 * w);
            *b *= 1.0 - depth * (0.5 + 0.5 * w * (1.0 - 2.0 * pan));
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        self.phase = 0.0;
        self.soft = Pole::default();
    }
}

struct Ring {
    rate: f32,
    hz: Smooth,
    k: f32,
    phase: f32,
}

fn ring_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Ring { rate, hz: Smooth::new(8.0), k: smooth_k(30.0, rate), phase: 0.0 })
}

impl Fx for Ring {
    fn set(&mut self, _: usize, v: f32) {
        self.hz.set(v.log2());
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            self.phase = (self.phase + self.hz.next(self.k).exp2() / self.rate).fract();
            let m = (self.phase * TAU).sin();
            *a *= m;
            *b *= m;
        }
    }
    fn reset(&mut self) {
        self.hz.jump();
        self.phase = 0.0;
    }
}

/// Changes pitch without changing speed.
struct Pitch {
    s: Stretch,
    semis: f32,
    formant: f32,
    delay: usize,
    input: Vec<f32>,
    output: Vec<f32>,
}

fn pitch_new(rate: f32) -> Box<dyn Fx> {
    let s = Stretch::preset_cheaper(2, rate as u32);
    let delay = s.input_latency() + s.output_latency();
    Box::new(Pitch { s, semis: 0.0, formant: 0.0, delay, input: vec![0.0; crate::BLOCK * 2], output: vec![0.0; crate::BLOCK * 2] })
}

impl Fx for Pitch {
    fn set(&mut self, i: usize, v: f32) {
        if i == 0 && v != self.semis {
            self.semis = v;
            // Above this the highest partials stop moving in step, which sounds cleaner.
            self.s.set_transpose_factor_semitones(v, Some(8000.0 / 48000.0));
        } else if i == 1 && v != self.formant {
            self.formant = v;
            self.s.set_formant_factor_semitones(v, true);
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let n = l.len();
        for i in 0..n {
            (self.input[i * 2], self.input[i * 2 + 1]) = (l[i], r[i]);
        }
        self.s.process(&self.input[..n * 2], &mut self.output[..n * 2]);
        for i in 0..n {
            (l[i], r[i]) = (self.output[i * 2], self.output[i * 2 + 1]);
        }
    }
    fn reset(&mut self) {
        self.s.reset();
    }
    fn latency(&self) -> usize {
        self.delay
    }
}

/// Something passing by: pitch, level and side all come from its real distance.
struct Doppler {
    rate: f32,
    v: [Smooth; 4],
    k: f32,
    line: Line,
    air: [Pole; 2],
}

fn doppler_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Doppler {
        rate,
        v: Default::default(),
        k: smooth_k(25.0, rate),
        line: Line::new((rate * 1.0) as usize),
        air: Default::default(),
    })
}

impl Fx for Doppler {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(3)].set(v);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let [pos, near, amount, air] = [0, 1, 2, 3].map(|i| self.v[i].next(self.k));
            self.line.push((*a + *b) * 0.5);
            let dist = (pos * pos + near * near).sqrt();
            // 343 metres per second.
            let x = self.line.read(1.0 + (dist * amount / 343.0 * self.rate).min(self.rate * 0.95));
            let level = near.max(1.0) / dist.max(1.0);
            let pan = pos / dist.max(0.01);
            let (gl, gr) = (((1.0 - pan) * PI / 4.0).sin(), ((1.0 + pan) * PI / 4.0).sin());
            let k = pole_k((20000.0 / (1.0 + dist * air * 0.08)).max(300.0), self.rate);
            *a = self.air[0].low(x * level * gl * 1.414, k);
            *b = self.air[1].low(x * level * gr * 1.414, k);
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        self.line.clear();
        self.air = Default::default();
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "chorus",
            name: "Chorus",
            group: "Movement",
            help: "Thickens a sound with slightly moving copies.",
            params: vec![
                p("rate", "Rate", 0.02, 8.0, 0.6, Hz).log(),
                p("depth", "Depth", 0.0, 1.0, 0.4, Percent),
                p("back", "Feedback", 0.0, 0.4, 0.0, Percent),
                p("spread", "Spread", 0.0, 1.0, 1.0, Percent),
            ],
            presets: &[("Subtle", &[("depth", 0.2), ("rate", 0.4)]), ("Seasick", &[("depth", 1.0), ("rate", 2.5)])],
            side: false,
            make: crate::Make::Own(chorus_new::<false>),
        },
        Spec {
            kind: "flanger",
            name: "Flanger",
            group: "Movement",
            help: "The sweep of a jet passing over. Good on whooshes.",
            params: vec![
                p("rate", "Rate", 0.02, 8.0, 0.25, Hz).log(),
                p("depth", "Depth", 0.0, 1.0, 0.6, Percent),
                p("back", "Feedback", -0.95, 0.95, 0.5, Percent),
                p("spread", "Spread", 0.0, 1.0, 0.5, Percent),
            ],
            presets: &[
                ("Jet", &[("rate", 0.1), ("depth", 1.0), ("back", 0.8)]),
                ("Robot", &[("rate", 0.02), ("depth", 0.1), ("back", 0.93)]),
            ],
            side: false,
            make: crate::Make::Own(chorus_new::<true>),
        },
        Spec {
            kind: "phaser",
            name: "Phaser",
            group: "Movement",
            help: "A softer, swirling sweep.",
            params: vec![
                p("rate", "Rate", 0.02, 8.0, 0.4, Hz).log(),
                p("depth", "Depth", 0.0, 1.0, 0.7, Percent),
                p("back", "Feedback", 0.0, 0.9, 0.3, Percent),
                p("centre", "Centre", 100.0, 5000.0, 800.0, Hz).log(),
            ],
            presets: &[("Slow swirl", &[("rate", 0.12), ("back", 0.6)])],
            side: false,
            make: crate::Make::Own(phaser_new),
        },
        Spec {
            kind: "tremolo",
            name: "Tremolo and auto-pan",
            group: "Movement",
            help: "Level that pulses, in place or from side to side.",
            params: vec![
                p("rate", "Rate", 0.05, 40.0, 5.0, Hz).log(),
                p("depth", "Depth", 0.0, 1.0, 0.6, Percent),
                p("pan", "Side to side", 0.0, 1.0, 0.0, Percent),
                choice("shape", "Shape", &["Sine", "Triangle", "Square", "Falling"], 0),
                choice("sync", "In time", &["Free", "1/2", "1/4", "1/8", "1/16", "1/32"], 0),
            ],
            presets: &[
                ("Auto-pan", &[("rate", 0.5), ("depth", 1.0), ("pan", 1.0)]),
                ("Chopper", &[("shape", 2.0), ("sync", 4.0), ("depth", 1.0)]),
                ("Pumping", &[("shape", 3.0), ("sync", 2.0), ("depth", 0.9)]),
            ],
            side: false,
            make: crate::Make::Own(tremolo_new),
        },
        Spec {
            kind: "ring",
            name: "Ring modulator",
            group: "Movement",
            help: "Metallic and robotic tones.",
            params: vec![p("freq", "Frequency", 1.0, 8000.0, 220.0, Hz).log()],
            presets: &[("Robot voice", &[("freq", 45.0)]), ("Bell", &[("freq", 1370.0)])],
            side: false,
            make: crate::Make::Own(ring_new),
        },
        Spec {
            kind: "pitch",
            name: "Pitch shift",
            group: "Movement",
            help: "Higher or lower at the same speed. Character keeps a voice natural or changes it.",
            params: vec![p("pitch", "Pitch", -24.0, 24.0, 0.0, Semitones), p("formant", "Character", -12.0, 12.0, 0.0, Semitones)],
            presets: &[
                ("Giant", &[("pitch", -7.0), ("formant", -4.0)]),
                ("Tiny", &[("pitch", 9.0), ("formant", 5.0)]),
                ("Octave down", &[("pitch", -12.0)]),
            ],
            side: false,
            make: crate::Make::Own(pitch_new),
        },
        Spec {
            kind: "doppler",
            name: "Pass-by",
            group: "Movement",
            help: "Automate Position from negative to positive: pitch, level and side follow like a real pass-by.",
            params: vec![
                p("pos", "Position (m)", -150.0, 150.0, 0.0, None),
                p("near", "Closest (m)", 1.0, 50.0, 4.0, None).log(),
                p("amount", "Pitch bend", 0.0, 3.0, 1.0, Percent),
                p("air", "Air", 0.0, 1.0, 0.5, Percent),
            ],
            presets: &[("Close and dramatic", &[("near", 1.5), ("amount", 2.0)])],
            side: false,
            make: crate::Make::Own(doppler_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::test::*;

    /// Frequency from the spacing of upward zero crossings.
    pub fn freq(x: &[f32]) -> f32 {
        let c: Vec<usize> = x.windows(2).enumerate().filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0).map(|(i, _)| i).collect();
        (c.len() - 1) as f32 * RATE / (c[c.len() - 1] - c[0]) as f32
    }

    #[test]
    fn pitch_shift_hits_the_note() {
        for (semis, want) in [(12.0, 880.0), (-12.0, 220.0), (7.0, 659.26)] {
            let mut fx = make("pitch", &[("pitch", semis)]);
            let mut l = sine(440.0, 0.4, 96000);
            let mut r = l.clone();
            run(&mut *fx, &mut l, &mut r, 64);
            let f = freq(&l[48000..90000]);
            assert!((f / want - 1.0).abs() < 0.01, "{semis}: {f} Hz");
        }
    }

    #[test]
    fn a_pass_by_drops_in_pitch() {
        let s = crate::spec("doppler").unwrap();
        let mut fx = s.make(RATE);
        fx.set(0, -60.0);
        fx.reset();
        let mut l = sine(500.0, 0.5, 96000);
        let mut r = l.clone();
        for (k, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
            fx.set(0, -60.0 + 120.0 * k as f32 / 1500.0); // 60 m/s
            fx.run(a, b, None);
        }
        let (before, after) = (freq(&l[10000..30000]), freq(&r[66000..86000]));
        // 500 Hz times 1 plus or minus 60/343.
        assert!((before - 587.0).abs() < 6.0 && (after - 412.5).abs() < 6.0, "{before} then {after}");
    }
}
