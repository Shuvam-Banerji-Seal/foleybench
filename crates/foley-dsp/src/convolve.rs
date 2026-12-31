//! Putting a sound into a real space, by convolution with its echo.

use crate::{BLOCK, Fx, Line, Rng, Side, Smooth, Spec, Unit::*, choice, filter::*, gain, p, resample::resample, smooth_k};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::sync::Arc;

const P: usize = 1024;

/// The echo of a space: left and right.
pub type Echo = (Vec<f32>, Vec<f32>);

pub const SPACES: &[&str] = &["Own file", "Wooden room", "Tiled bathroom", "Stairwell", "Inside a car", "Metal tank", "Cave", "Forest"];

struct Convolve {
    k: f32,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    /// The echo in parts, as spectra. Left and right.
    echo: [Vec<Vec<Complex32>>; 2],
    /// Spectra of the latest input, as a ring.
    past: [Vec<Vec<Complex32>>; 2],
    head: usize,
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    at: usize,
    time: Vec<f32>,
    sum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    pre: [Line; 2],
    predelay: Smooth,
    level: Smooth,
    rate: f32,
    lp: [Pole; 2],
    hp: [Pole; 2],
    low: f32,
    high: f32,
    secs: f32,
}

fn convolve_new(rate: f32) -> Box<dyn Fx> {
    let mut plan = RealFftPlanner::<f32>::new();
    let (fwd, inv) = (plan.plan_fft_forward(P * 2), plan.plan_fft_inverse(P * 2));
    let line = || Line::new((rate * 0.26) as usize);
    Box::new(Convolve {
        k: smooth_k(20.0, rate),
        echo: Default::default(),
        past: Default::default(),
        head: 0,
        input: [vec![0.0; P * 2], vec![0.0; P * 2]],
        output: [vec![0.0; P], vec![0.0; P]],
        at: 0,
        time: vec![0.0; P * 2],
        sum: fwd.make_output_vec(),
        scratch: vec![Complex32::default(); fwd.get_scratch_len().max(inv.get_scratch_len())],
        pre: [line(), line()],
        predelay: Smooth::new(0.0),
        level: Smooth::new(1.0),
        rate,
        lp: Default::default(),
        hp: Default::default(),
        low: 0.0,
        high: 1.0,
        secs: 0.0,
        fwd,
        inv,
    })
}

impl Convolve {
    /// One part of the input is complete.
    fn part(&mut self) {
        let n = self.echo[0].len();
        if n == 0 {
            self.output.iter_mut().for_each(|o| o.fill(0.0));
            return;
        }
        self.head = (self.head + n - 1) % n;
        for ch in 0..2 {
            self.time.copy_from_slice(&self.input[ch]);
            let _ = self.fwd.process_with_scratch(&mut self.time, &mut self.past[ch][self.head], &mut self.scratch);
            self.sum.fill(Complex32::default());
            for (i, e) in self.echo[ch].iter().enumerate() {
                let x = &self.past[ch][(self.head + i) % n];
                for ((s, a), b) in self.sum.iter_mut().zip(x).zip(e) {
                    s.re += a.re * b.re - a.im * b.im;
                    s.im += a.re * b.im + a.im * b.re;
                }
            }
            (self.sum[0].im, self.sum[P].im) = (0.0, 0.0);
            let _ = self.inv.process_with_scratch(&mut self.sum, &mut self.time, &mut self.scratch);
            for (o, v) in self.output[ch].iter_mut().zip(&self.time[P..]) {
                *o = v / (P * 2) as f32;
            }
            self.input[ch].copy_within(P.., 0);
        }
    }
}

impl Fx for Convolve {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            1 => self.predelay.set(v * 0.001 * self.rate),
            2 => self.low = pole_k(v, self.rate),
            3 => self.high = if v > 19_900.0 { 1.0 } else { pole_k(v, self.rate) },
            4 => self.level.set(gain(v)),
            // The space itself is given to `impulse`, before the sound starts.
            _ => {}
        }
    }
    fn impulse(&mut self, l: &[f32], r: &[f32]) {
        let len = l.len().min(self.rate as usize * 12);
        // As loud as the sound that goes in, whatever the recording's level.
        let power: f32 = l[..len].iter().chain(&r[..len.min(r.len())]).map(|v| v * v).sum::<f32>() * 0.5;
        let k = 0.5 / power.sqrt().max(1e-6);
        for (ch, x) in [l, r].into_iter().enumerate() {
            self.echo[ch] = x[..len.min(x.len())]
                .chunks(P)
                .map(|c| {
                    let mut t = vec![0.0; P * 2];
                    t.iter_mut().zip(c).for_each(|(t, v)| *t = v * k);
                    let mut out = self.fwd.make_output_vec();
                    let _ = self.fwd.process(&mut t, &mut out);
                    out
                })
                .collect();
        }
        let n = self.echo[0].len().max(self.echo[1].len());
        for ch in 0..2 {
            self.echo[ch].resize(n, self.fwd.make_output_vec());
            self.past[ch] = vec![self.fwd.make_output_vec(); n];
        }
        self.secs = len as f32 / self.rate;
        self.head = 0;
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let d = self.predelay.next(self.k) + 1.0;
            let g = self.level.next(self.k);
            for (ch, x) in [a, b].into_iter().enumerate() {
                self.pre[ch].push(*x);
                self.input[ch][P + self.at] = self.pre[ch].read(d);
                let mut y = self.output[ch][self.at];
                y = self.lp[ch].low(y, self.high);
                y -= self.hp[ch].low(y, self.low);
                *x = y * g;
            }
            self.at += 1;
            if self.at == P {
                self.at = 0;
                self.part();
            }
        }
    }
    fn reset(&mut self) {
        self.past.iter_mut().flatten().for_each(|p| p.fill(Complex32::default()));
        self.input.iter_mut().chain(&mut self.output).for_each(|b| b.fill(0.0));
        self.pre.iter_mut().for_each(|p| p.clear());
        (self.lp, self.hp) = Default::default();
        self.at = 0;
        self.predelay.jump();
        self.level.jump();
    }
    fn latency(&self) -> usize {
        // One part, and the one sample the pre-delay needs at least.
        P + 1
    }
    fn tail(&self) -> f32 {
        self.secs.max(0.5)
    }
}

/// Builds the echo of a space that has no recording.
pub fn space(kind: usize, rate: u32) -> Echo {
    // Decay in seconds for low, middle and high sound; first echoes as delay in
    // milliseconds and level; how dense the tail is; resonances.
    type Room = ([f32; 3], &'static [(f32, f32)], f32, &'static [(f32, f32, f32)]);
    let room: Room = match kind {
        1 => ([0.45, 0.38, 0.22], &[(3.1, 0.7), (5.7, 0.6), (8.9, 0.45), (13.3, 0.35), (17.9, 0.25)], 0.5, &[(140.0, 4.0, 3.0)]),
        2 => (
            [0.7, 1.1, 0.95],
            &[(2.2, 0.8), (3.4, 0.75), (4.9, 0.7), (6.1, 0.6), (8.3, 0.5), (10.9, 0.4)],
            0.9,
            &[(320.0, 5.0, 4.0), (1250.0, 6.0, 3.0)],
        ),
        3 => ([2.6, 2.3, 1.2], &[(9.0, 0.6), (17.0, 0.55), (27.0, 0.5), (41.0, 0.4), (58.0, 0.35), (79.0, 0.3)], 0.8, &[(210.0, 6.0, 3.0)]),
        4 => ([0.12, 0.07, 0.04], &[(1.1, 0.8), (1.9, 0.6), (2.8, 0.5), (3.9, 0.3)], 0.35, &[(90.0, 3.0, 7.0), (420.0, 4.0, 3.0)]),
        5 => (
            [3.4, 2.6, 1.4],
            &[(4.0, 0.7), (8.1, 0.65), (12.2, 0.6), (16.4, 0.55)],
            0.7,
            &[(187.0, 30.0, 12.0), (431.0, 40.0, 10.0), (763.0, 40.0, 8.0), (1190.0, 50.0, 7.0)],
        ),
        6 => ([5.2, 3.6, 1.1], &[(23.0, 0.4), (47.0, 0.45), (71.0, 0.35), (113.0, 0.4), (167.0, 0.3)], 0.75, &[(110.0, 3.0, 4.0)]),
        _ => ([0.5, 0.9, 0.7], &[(31.0, 0.12), (58.0, 0.15), (83.0, 0.1), (127.0, 0.12), (190.0, 0.08), (260.0, 0.07)], 0.12, &[]),
    };
    let (decay, early, dense, peaks) = room;
    let fs = rate as f32;
    let n = (decay.iter().copied().fold(0.0, f32::max) * 1.25 * fs) as usize;
    let mut rng = Rng::new(kind as u64 + 40);
    let mut make = |side: f32| {
        // Three bands of noise, each dying away at its own speed.
        let split = [Coef::new(Kind::LowPass, 350.0, 0.7, 0.0, fs), Coef::new(Kind::HighPass, 3500.0, 0.7, 0.0, fs)];
        let (mut lo, mut hi) = (Svf::default(), Svf::default());
        let mut x: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / fs;
                // Fills up over the first moments, as reflections multiply.
                let fill = (t / 0.02).min(1.0);
                let v = if rng.unit() < 0.25 + 0.75 * dense { rng.both() } else { 0.0 };
                let (a, b) = (lo.next(&split[0], v), hi.next(&split[1], v));
                let e = |d: f32| (-6.9 * t / d).exp();
                (a * 1.6 * e(decay[0]) + (v - a - b) * e(decay[1]) + b * e(decay[2])) * fill * dense * 0.35
            })
            .collect();
        for (i, (ms, level)) in early.iter().enumerate() {
            // A little different on each side, so that it sounds wide.
            let at = ((ms * (1.0 + side * 0.07 * if i % 2 == 0 { 1.0 } else { -1.0 })) * 0.001 * fs) as usize;
            for k in 0..12 {
                if let Some(v) = x.get_mut(at + k) {
                    *v += level * (1.0 - k as f32 / 12.0) * if (i + k) % 2 == 0 { 0.5 } else { -0.3 };
                }
            }
        }
        for (hz, q, db) in peaks {
            let (c, mut s) = (Coef::new(Kind::Bell, *hz, *q, *db, fs), Svf::default());
            x.iter_mut().for_each(|v| *v = s.next(&c, *v));
        }
        let end = n / 10;
        (0..end).for_each(|i| x[n - 1 - i] *= i as f32 / end as f32);
        x
    };
    (make(1.0), make(-1.0))
}

/// Brings a recorded echo to the project's rate and cuts silence before it.
pub fn prepare(l: &[f32], r: &[f32], from: u32, to: u32) -> Echo {
    let top = l.iter().chain(r).fold(0f32, |m, v| m.max(v.abs()));
    let start = l.iter().zip(r).position(|(a, b)| a.abs().max(b.abs()) > top * 0.02).unwrap_or(0);
    let k = to as f64 / from as f64;
    (resample(&l[start..], k), resample(&r[start..], k))
}

pub(crate) fn specs() -> Vec<Spec> {
    const { assert!(BLOCK <= P) };
    vec![Spec {
        kind: "convolve",
        name: "Real spaces",
        group: "Space",
        help: "Puts the sound into a place, built in or from a recording of its echo (an impulse response).",
        params: vec![
            choice("space", "Space", SPACES, 1),
            p("pre", "Pre-delay", 0.0, 250.0, 0.0, Ms),
            p("low", "Low cut", 20.0, 1000.0, 60.0, Hz).log(),
            p("high", "High cut", 500.0, 20000.0, 20000.0, Hz).log(),
            p("level", "Level", -24.0, 24.0, 0.0, Db),
        ],
        presets: &[
            ("In the bathroom", &[("space", 2.0)]),
            ("Down the stairs", &[("space", 3.0), ("high", 9000.0)]),
            ("In a car", &[("space", 4.0)]),
            ("Inside a tank", &[("space", 5.0)]),
        ],
        side: false,
        make: crate::Make::Own(convolve_new),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::*;

    #[test]
    fn it_matches_plain_convolution() {
        let mut rng = Rng::new(3);
        let echo: Vec<f32> = (0..5000).map(|i| rng.both() * (-(i as f32) / 900.0).exp()).collect();
        let x: Vec<f32> = (0..9000).map(|_| rng.both() * 0.3).collect();
        let mut fx = make("convolve", &[("low", 20.0)]);
        fx.impulse(&echo, &echo);
        fx.reset();
        let (mut l, mut r) = (x.clone(), x.clone());
        l.resize(16000, 0.0);
        r.resize(16000, 0.0);
        run(&mut *fx, &mut l, &mut r, 64);
        let k = 0.5 / echo.iter().map(|v| v * v).sum::<f32>().sqrt();
        let d = fx.latency();
        // The low cut touches the result a little, so compare loosely.
        let (mut err, mut all) = (0.0f64, 0.0f64);
        for i in (0..9000).step_by(37) {
            let want: f32 = (0..=i.min(4999)).map(|j| echo[j] * x[i - j]).sum::<f32>() * k;
            err += ((l[i + d] - want) as f64).powi(2);
            all += (want as f64).powi(2);
        }
        assert!((err / all).sqrt() < 0.09, "{}", (err / all).sqrt());
    }

    #[test]
    fn spaces_are_different_and_end() {
        let len = |k: usize| {
            let (l, r) = space(k, 48000);
            assert!(l != r && l.iter().all(|v| v.is_finite()));
            let all: f32 = l.iter().map(|v| v * v).sum();
            let mut sum = 0.0;
            l.iter()
                .position(|v| {
                    sum += v * v;
                    sum > all * 0.99
                })
                .unwrap() as f32
                / 48000.0
        };
        let (car, room, cave) = (len(4), len(1), len(6));
        assert!(car < 0.06 && room < 0.4 && cave > 1.0, "{car} {room} {cave}");
    }
}
