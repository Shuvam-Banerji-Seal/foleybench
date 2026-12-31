//! Reverb, echo and stereo width.

use crate::{Fx, Line, Side, Smooth, Spec, Unit::*, choice, filter::*, p, smooth_k};
use std::f32::consts::TAU;

const LINES: usize = 8;
/// Line lengths at size 1, in milliseconds. Unrelated lengths avoid ringing.
const LENGTHS: [f32; LINES] = [31.7, 37.3, 41.9, 47.1, 53.3, 59.9, 67.1, 73.7];
const DIFFUSE: [f32; 4] = [4.31, 6.83, 9.77, 13.19];

struct Reverb {
    rate: f32,
    v: [f32; 7],
    k: f32,
    pre: [Line; 2],
    diff: [[Line; 4]; 2],
    lines: Vec<Line>,
    damp: [Pole; LINES],
    low: [Pole; 2],
    size: Smooth,
    width: Smooth,
    predelay: Smooth,
    phase: f32,
    gains: [f32; LINES],
}

fn reverb_new(rate: f32) -> Box<dyn Fx> {
    let ms = |x: f32| (x * 0.001 * rate) as usize;
    let d = || DIFFUSE.map(|m| Line::new(ms(m * 1.2) + 8));
    Box::new(Reverb {
        rate,
        v: [0.0; 7],
        k: smooth_k(60.0, rate),
        pre: [Line::new(ms(260.0)), Line::new(ms(260.0))],
        diff: [d(), d()],
        lines: LENGTHS.iter().map(|l| Line::new(ms(l * 2.1) + 64)).collect(),
        damp: Default::default(),
        low: Default::default(),
        size: Smooth::new(1.0),
        width: Smooth::new(1.0),
        predelay: Smooth::new(0.0),
        phase: 0.0,
        gains: [0.0; LINES],
    })
}

impl Reverb {
    /// Each line loses exactly as much as needed for the chosen decay time.
    fn update(&mut self) {
        let size = self.size.value();
        for (g, len) in self.gains.iter_mut().zip(LENGTHS) {
            *g = 10f32.powf(-3.0 * len * size * 0.001 / self.v[1].max(0.05));
        }
    }
}

impl Fx for Reverb {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(6)] = v;
        match i {
            0 => self.size.set(v),
            2 => self.predelay.set(v * 0.001 * self.rate),
            5 => self.width.set(v),
            _ => {}
        }
        self.update();
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let [_, _, _, damp, lowcut, _, motion] = self.v;
        let (damp, lowcut) = (pole_k(damp, self.rate), pole_k(lowcut, self.rate));
        let was = self.size.value();
        if self.size.skip(l.len(), self.k) != was {
            self.update();
        }
        let (size, ms) = (self.size.value(), 0.001 * self.rate);
        let step = 0.7 / self.rate;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let pre = self.predelay.next(self.k) + 1.0;
            let mut x = [0.0; 2];
            for (ch, input) in [*a, *b].into_iter().enumerate() {
                self.pre[ch].push(input);
                let mut v = self.pre[ch].read(pre);
                v -= self.low[ch].low(v, lowcut);
                // Short all-pass echoes turn a click into a smooth wash.
                for (n, d) in self.diff[ch].iter_mut().enumerate() {
                    let old = d.get((DIFFUSE[n] * ms * if ch == 0 { 1.0 } else { 1.09 }) as usize);
                    let new = v + 0.62 * old;
                    d.push(new);
                    v = old - 0.62 * new;
                }
                x[ch] = v;
            }
            self.phase = (self.phase + step).fract();
            let mut out = [0.0; LINES];
            for (n, o) in out.iter_mut().enumerate() {
                let sway = ((self.phase + n as f32 / LINES as f32) * TAU).sin() * motion * 0.35 * ms;
                let v = self.lines[n].read(LENGTHS[n] * size * ms + sway);
                *o = self.damp[n].low(v, damp) * self.gains[n];
            }
            // Every line feeds every other, without gaining or losing energy.
            let mean = out.iter().sum::<f32>() * (2.0 / LINES as f32);
            for (n, line) in self.lines.iter_mut().enumerate() {
                line.push(out[n] - mean + x[n % 2] * 0.35);
            }
            let left = out[0] - out[2] + out[4] - out[6];
            let right = out[1] - out[3] + out[5] - out[7];
            let w = self.width.next(self.k);
            let (m, s) = ((left + right) * 0.5, (left - right) * 0.5 * w);
            (*a, *b) = ((m + s) * 1.1, (m - s) * 1.1);
        }
    }
    fn reset(&mut self) {
        self.pre.iter_mut().chain(self.diff.iter_mut().flatten()).chain(&mut self.lines).for_each(|l| l.clear());
        self.damp = Default::default();
        self.low = Default::default();
        self.size.jump();
        self.width.jump();
        self.predelay.jump();
        self.phase = 0.0;
        self.update();
    }
    fn tail(&self) -> f32 {
        self.v[1] + self.v[2] * 0.001
    }
}

/// Lengths of the synced echoes, in beats.
const SYNC: [f32; 8] = [0.0, 0.25, 1.0 / 3.0, 0.5, 0.75, 1.0, 1.5, 2.0];

struct Delay {
    rate: f32,
    v: [f32; 7],
    bpm: f32,
    time: Smooth,
    k: f32,
    phase: f32,
    line: [Line; 2],
    lp: [Pole; 2],
    hp: [Pole; 2],
}

fn delay_new(rate: f32) -> Box<dyn Fx> {
    let n = (rate * 4.1) as usize;
    Box::new(Delay {
        rate,
        v: [0.0; 7],
        bpm: 120.0,
        time: Smooth::new(1000.0),
        k: smooth_k(70.0, rate),
        phase: 0.0,
        line: [Line::new(n), Line::new(n)],
        lp: Default::default(),
        hp: Default::default(),
    })
}

impl Delay {
    fn update(&mut self) {
        let beats = SYNC[(self.v[1] as usize).min(7)];
        let ms = if beats > 0.0 { beats * 60_000.0 / self.bpm } else { self.v[0] };
        self.time.set((ms * 0.001 * self.rate).clamp(2.0, self.rate * 4.0));
    }
}

impl Fx for Delay {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(6)] = v;
        self.update();
    }
    fn tempo(&mut self, bpm: f32) {
        self.bpm = bpm.max(10.0);
        self.update();
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let [_, _, feedback, cross, low, high, drift] = self.v;
        let (hp, lp) = (pole_k(low, self.rate), pole_k(high, self.rate));
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let t = self.time.next(self.k);
            // Slow and fast unevenness of a worn tape machine.
            self.phase = (self.phase + 0.7 / self.rate).fract();
            let wow = ((self.phase * TAU).sin() + 0.35 * (self.phase * 9.0 * TAU).sin()) * drift * 0.0016 * self.rate;
            let (t0, t1) = ((t + wow).max(2.0), (t - wow * 0.8).max(2.0));
            let mut e = [self.line[0].read(t0), self.line[1].read(t1)];
            for (ch, e) in e.iter_mut().enumerate() {
                *e = self.lp[ch].low(*e, lp);
                *e -= self.hp[ch].low(*e, hp);
            }
            // At full cross, sound enters on the left and bounces.
            let mono = (*a + *b) * 0.5;
            let (ia, ib) = (*a + (mono - *a) * cross, *b * (1.0 - cross));
            let soft = |x: f32| x.tanh();
            self.line[0].push(ia + soft(e[0] * (1.0 - cross) + e[1] * cross) * feedback);
            self.line[1].push(ib + soft(e[1] * (1.0 - cross) + e[0] * cross) * feedback);
            (*a, *b) = (e[0], e[1]);
        }
    }
    fn reset(&mut self) {
        self.line.iter_mut().for_each(|l| l.clear());
        (self.lp, self.hp) = Default::default();
        self.time.jump();
    }
    fn tail(&self) -> f32 {
        let t = self.time.target() / self.rate;
        let repeats = if self.v[2] < 0.01 { 1.0 } else { (-6.9 / self.v[2].min(0.98).ln()).min(60.0) };
        (t * (repeats + 1.0)).min(20.0)
    }
}

struct Width {
    rate: f32,
    k: f32,
    width: Smooth,
    mono: f32,
    low: [Svf; 2],
    c: Coef,
}

fn width_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Width { rate, k: smooth_k(15.0, rate), width: Smooth::new(1.0), mono: 20.0, low: Default::default(), c: Coef::default() })
}

impl Fx for Width {
    fn set(&mut self, i: usize, v: f32) {
        if i == 0 {
            self.width.set(v);
        } else {
            self.mono = v;
            self.c = Coef::new(Kind::HighPass, v, 0.7, 0.0, self.rate);
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let m = (*a + *b) * 0.5;
            let mut s = (*a - *b) * 0.5 * self.width.next(self.k);
            if self.mono > 21.0 {
                s = self.low[0].next(&self.c, s);
            }
            (*a, *b) = (m + s, m - s);
        }
    }
    fn reset(&mut self) {
        self.width.jump();
        self.low = Default::default();
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "reverb",
            name: "Reverb",
            group: "Space",
            help: "From a small room to a cathedral. Lower the mix to blend it in.",
            params: vec![
                p("size", "Size", 0.15, 2.0, 0.8, None),
                p("decay", "Decay", 0.1, 20.0, 1.6, Sec).log(),
                p("pre", "Pre-delay", 0.0, 250.0, 12.0, Ms),
                p("damp", "Damping", 500.0, 20000.0, 6500.0, Hz).log(),
                p("low", "Low cut", 20.0, 1000.0, 120.0, Hz).log(),
                p("width", "Width", 0.0, 1.5, 1.0, Percent),
                p("motion", "Movement", 0.0, 1.0, 0.3, Percent),
            ],
            presets: &[
                ("Small room", &[("size", 0.3), ("decay", 0.4), ("pre", 3.0), ("damp", 7000.0)]),
                ("Bright plate", &[("size", 0.5), ("decay", 1.8), ("pre", 0.0), ("damp", 14000.0), ("low", 200.0)]),
                ("Concert hall", &[("size", 1.2), ("decay", 2.8), ("pre", 28.0), ("damp", 5500.0)]),
                ("Cathedral", &[("size", 1.8), ("decay", 6.5), ("pre", 45.0), ("damp", 4000.0)]),
                ("Dark space", &[("size", 2.0), ("decay", 12.0), ("damp", 1500.0), ("motion", 0.8)]),
                ("Metal box", &[("size", 0.15), ("decay", 0.9), ("damp", 16000.0), ("motion", 0.0)]),
            ],
            side: false,
            make: crate::Make::Own(reverb_new),
        },
        Spec {
            kind: "delay",
            name: "Delay",
            group: "Space",
            help: "Echoes, free or in time with the tempo.",
            params: vec![
                p("time", "Time", 1.0, 2000.0, 320.0, Ms).log(),
                choice("sync", "In time", &["Free", "1/16", "1/8 triplet", "1/8", "1/8 dotted", "1/4", "1/4 dotted", "1/2"], 0),
                p("feedback", "Feedback", 0.0, 0.98, 0.35, Percent),
                p("cross", "Ping-pong", 0.0, 1.0, 0.0, Percent),
                p("low", "Low cut", 20.0, 2000.0, 100.0, Hz).log(),
                p("high", "High cut", 500.0, 20000.0, 7000.0, Hz).log(),
                p("drift", "Tape drift", 0.0, 1.0, 0.0, Percent),
            ],
            presets: &[
                ("Slap", &[("time", 95.0), ("feedback", 0.0)]),
                ("Bounce", &[("sync", 4.0), ("cross", 1.0), ("feedback", 0.5)]),
                ("Distant", &[("time", 480.0), ("feedback", 0.6), ("high", 2200.0), ("low", 300.0)]),
                ("Worn tape", &[("time", 380.0), ("feedback", 0.55), ("high", 3200.0), ("drift", 0.7)]),
            ],
            side: false,
            make: crate::Make::Own(delay_new),
        },
        Spec {
            kind: "width",
            name: "Stereo width",
            group: "Space",
            help: "Narrower or wider, with the option to keep low sounds in the middle.",
            params: vec![p("width", "Width", 0.0, 2.0, 1.0, Percent), p("mono", "Mono below", 20.0, 500.0, 20.0, Hz).log()],
            presets: &[("Mono", &[("width", 0.0)]), ("Wide, solid bass", &[("width", 1.5), ("mono", 140.0)])],
            side: false,
            make: crate::Make::Own(width_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::{db, test::*};

    #[test]
    fn reverb_decays_in_the_time_it_says() {
        for decay in [0.6, 1.5, 3.0] {
            let mut fx = make("reverb", &[("decay", decay), ("damp", 20000.0), ("low", 20.0), ("motion", 0.0), ("pre", 0.0)]);
            let mut l = vec![0.0; (decay * 48000.0) as usize + 24000];
            l[0] = 1.0;
            let mut r = l.clone();
            run(&mut *fx, &mut l, &mut r, 64);
            // Energy still to come, fitted between -5 and -35 dB.
            let mut sum = 0.0f64;
            let mut left: Vec<f64> = l
                .iter()
                .rev()
                .map(|x| {
                    sum += (*x as f64).powi(2);
                    sum
                })
                .collect();
            left.reverse();
            let when = |d: f64| left.iter().position(|e| 10.0 * (e / left[0]).log10() < d).unwrap() as f64 / 48000.0;
            let rt = (when(-35.0) - when(-5.0)) * 2.0;
            assert!((rt / decay as f64 - 1.0).abs() < 0.2, "asked {decay}, got {rt}");
            assert!(l.iter().all(|x| x.abs() < 1.0));
        }
    }

    #[test]
    fn echoes_arrive_on_time() {
        let echo = |set: &[(&str, f32)], bpm: f32| {
            let mut fx = make("delay", set);
            fx.tempo(bpm);
            fx.reset();
            let mut l = vec![0.0; 48000];
            l[0] = 1.0;
            let mut r = l.clone();
            run(&mut *fx, &mut l, &mut r, 64);
            (0..48000).max_by(|a, b| l[*a].abs().total_cmp(&l[*b].abs())).unwrap() as f32 / 48.0
        };
        assert!((echo(&[("time", 250.0), ("feedback", 0.0)], 120.0) - 250.0).abs() < 0.2);
        assert!((echo(&[("sync", 3.0), ("feedback", 0.0)], 100.0) - 300.0).abs() < 0.2);
    }

    #[test]
    fn width_zero_is_mono() {
        let mut fx = make("width", &[("width", 0.0)]);
        let (mut l, mut r) = (sine(300.0, 0.5, 4800), sine(410.0, 0.3, 4800));
        run(&mut *fx, &mut l, &mut r, 64);
        assert_eq!(l, r);
        assert!(db(rms(&l)) > -20.0);
    }
}
