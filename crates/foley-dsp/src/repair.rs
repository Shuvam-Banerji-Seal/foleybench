//! Noise and hum removal.

use crate::{Fx, Side, Spec, Unit::*, choice, filter::*, p};
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::sync::Arc;

const N: usize = 2048;
const HOP: usize = N / 4;

struct Channel {
    input: Vec<f32>,
    output: Vec<f32>,
    /// Smoothed gain per frequency.
    g: Vec<f32>,
    power: Vec<f32>,
}

/// Learns steady background noise and turns it down, frequency by frequency.
struct DeNoise {
    amount: f32,
    sense: f32,
    speed: f32,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    ch: [Channel; 2],
    noise: Vec<f32>,
    /// Lowest recent level of each frequency: what remains when nothing else sounds.
    low: Vec<f32>,
    frames: u32,
    at: usize,
    time: Vec<f32>,
    freq: [Vec<Complex32>; 2],
    scratch: Vec<Complex32>,
    shown: f32,
}

fn denoise_new(_: f32) -> Box<dyn Fx> {
    let mut plan = RealFftPlanner::<f32>::new();
    let (fwd, inv) = (plan.plan_fft_forward(N), plan.plan_fft_inverse(N));
    let bins = N / 2 + 1;
    let scratch = vec![Complex32::default(); fwd.get_scratch_len().max(inv.get_scratch_len())];
    let ch = || Channel { input: vec![0.0; N], output: vec![0.0; N], g: vec![1.0; bins], power: vec![0.0; bins] };
    Box::new(DeNoise {
        amount: 12.0,
        sense: 1.0,
        speed: 0.5,
        window: (0..N).map(|i| (std::f32::consts::PI * i as f32 / N as f32).sin()).collect(),
        ch: [ch(), ch()],
        noise: vec![0.0; bins],
        low: vec![f32::MAX; bins],
        frames: 0,
        at: 0,
        time: vec![0.0; N],
        freq: [fwd.make_output_vec(), fwd.make_output_vec()],
        scratch,
        fwd,
        inv,
        shown: 0.0,
    })
}

impl DeNoise {
    fn frame(&mut self) {
        let bins = N / 2 + 1;
        for (ch, freq) in self.ch.iter_mut().zip(&mut self.freq) {
            for i in 0..N {
                self.time[i] = ch.input[(self.at + i) % N] * self.window[i];
            }
            let _ = self.fwd.process_with_scratch(&mut self.time, freq, &mut self.scratch);
            for (p, f) in ch.power.iter_mut().zip(freq.iter()) {
                *p += (f.norm_sqr() - *p) * 0.4;
            }
        }
        // Follow the quietest level seen: down at once, up very slowly.
        self.frames = self.frames.saturating_add(1);
        let rise = if self.frames < 8 { 1.0 } else { 1.0 + 0.004 * (0.2 + self.speed) };
        for k in 0..bins {
            let now = (self.ch[0].power[k] + self.ch[1].power[k]) * 0.5 + 1e-9;
            self.low[k] = if now < self.low[k] { self.low[k].min(1e30) + (now - self.low[k].min(1e30)) * 0.3 } else { self.low[k] * rise };
            // The floor of a fluctuating level lies below its average.
            self.noise[k] = self.low[k] * 2.2;
        }
        let floor = 10f32.powf(-self.amount / 20.0);
        let mut total = (0.0, 0.0);
        for (ch, freq) in self.ch.iter_mut().zip(&mut self.freq) {
            for k in 0..bins {
                let ratio = self.noise[k] * self.sense / (ch.power[k] + 1e-9);
                let want = (1.0 - ratio).max(0.0).sqrt().max(floor);
                // Open quickly for speech, close gently.
                ch.g[k] += (want - ch.g[k]) * if want > ch.g[k] { 0.7 } else { 0.25 };
            }
            let mut prev = ch.g[0];
            for k in 0..bins {
                let next = ch.g[(k + 1).min(bins - 1)];
                let g = 0.25 * prev + 0.5 * ch.g[k] + 0.25 * next;
                prev = ch.g[k];
                total.0 += freq[k].norm_sqr();
                freq[k] *= g;
                total.1 += freq[k].norm_sqr();
            }
            (freq[0].im, freq[bins - 1].im) = (0.0, 0.0);
            let _ = self.inv.process_with_scratch(freq, &mut self.time, &mut self.scratch);
            for i in 0..N {
                ch.output[(self.at + i) % N] += self.time[i] * self.window[i] / (N as f32 * 2.0);
            }
        }
        self.shown = if total.0 > 1e-9 { (10.0 * (total.0 / total.1.max(1e-12)).log10()).clamp(0.0, 60.0) } else { 0.0 };
    }
}

impl Fx for DeNoise {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.amount = v,
            1 => self.sense = 10f32.powf(v / 10.0),
            _ => self.speed = v,
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            for (ch, x) in self.ch.iter_mut().zip([a, b]) {
                ch.input[self.at] = *x;
                // Read the finished sample, and leave the space empty for the next lap.
                *x = std::mem::take(&mut ch.output[self.at]);
            }
            self.at = (self.at + 1) % N;
            if self.at.is_multiple_of(HOP) {
                self.frame();
            }
        }
    }
    fn reset(&mut self) {
        for c in &mut self.ch {
            c.input.fill(0.0);
            c.output.fill(0.0);
            c.g.fill(1.0);
            c.power.fill(0.0);
        }
        self.low.fill(f32::MAX);
        (self.frames, self.at, self.shown) = (0, 0, 0.0);
    }
    fn latency(&self) -> usize {
        N
    }
    fn tail(&self) -> f32 {
        0.05
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

const HARMONICS: usize = 10;

struct DeHum {
    rate: f32,
    base: f32,
    depth: f32,
    count: usize,
    c: [Coef; HARMONICS],
    s: [[Svf; HARMONICS]; 2],
}

fn dehum_new(rate: f32) -> Box<dyn Fx> {
    Box::new(DeHum { rate, base: 50.0, depth: -30.0, count: 6, c: Default::default(), s: Default::default() })
}

impl DeHum {
    fn update(&mut self) {
        for (i, c) in self.c.iter_mut().enumerate() {
            let hz = self.base * (i + 1) as f32;
            // A deep cut from a bell is wide, so undo that to stay a few hertz narrow.
            let q = (10.0 + hz / 25.0) / 10f32.powf(self.depth / 40.0);
            *c = Coef::new(Kind::Bell, hz, q, self.depth, self.rate);
        }
    }
}

impl Fx for DeHum {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.base = if v < 0.5 { 50.0 } else { 60.0 },
            1 => self.depth = v,
            _ => self.count = (v as usize).clamp(1, HARMONICS),
        }
        self.update();
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        for (ch, s) in [l, r].into_iter().zip(&mut self.s) {
            for x in ch.iter_mut() {
                for (s, c) in s.iter_mut().zip(&self.c).take(self.count) {
                    *x = s.next(c, *x);
                }
            }
        }
    }
    fn reset(&mut self) {
        self.s = Default::default();
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "denoise",
            name: "Noise reduction",
            group: "Repair",
            help: "Learns steady noise such as fans or hiss, and turns it down.",
            params: vec![
                p("amount", "Reduce by", 0.0, 40.0, 12.0, Db),
                p("sense", "Strength", -10.0, 12.0, 0.0, Db),
                p("speed", "Follow changes", 0.0, 1.0, 0.5, Percent),
            ],
            presets: &[("Light", &[("amount", 6.0)]), ("Strong", &[("amount", 24.0), ("sense", 4.0)])],
            side: false,
            make: crate::Make::Own(denoise_new),
        },
        Spec {
            kind: "dehum",
            name: "Hum removal",
            group: "Repair",
            help: "Removes mains hum and its overtones.",
            params: vec![
                choice("mains", "Mains", &["50 Hz", "60 Hz"], 0),
                p("depth", "Depth", -60.0, 0.0, -36.0, Db),
                p("count", "Overtones", 1.0, 10.0, 6.0, None),
            ],
            presets: &[("Buzz", &[("count", 10.0), ("depth", -48.0)])],
            side: false,
            make: crate::Make::Own(dehum_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::{Rng, db, test::*};

    #[test]
    fn noise_goes_down_and_the_voice_stays() {
        let mut rng = Rng::new(5);
        let n = 48000 * 4;
        let noise: Vec<f32> = (0..n).map(|_| rng.both() * 0.01).collect();
        let voice: Vec<f32> = sine(700.0, 0.3, n).iter().enumerate().map(|(i, x)| if i > n / 2 { *x } else { 0.0 }).collect();
        let mut l: Vec<f32> = noise.iter().zip(&voice).map(|(a, b)| a + b).collect();
        let mut r = l.clone();
        let mut fx = make("denoise", &[("amount", 20.0), ("sense", 3.0)]);
        run(&mut *fx, &mut l, &mut r, 64);
        let quiet = db(rms(&l[n / 4..n / 2]) / rms(&noise));
        assert!(quiet < -12.0, "noise only fell by {quiet} dB");
        let kept = db(rms(&l[n * 5 / 8..n]) / rms(&voice[n * 5 / 8..n]));
        assert!(kept.abs() < 0.5, "voice changed by {kept} dB");
    }

    #[test]
    fn with_nothing_to_remove_the_sound_only_arrives_later() {
        let mut fx = make("denoise", &[("amount", 0.0)]);
        let src = sine(440.0, 0.3, 48000);
        let (mut l, mut r) = (src.clone(), src.clone());
        run(&mut *fx, &mut l, &mut r, 64);
        let d = fx.latency();
        for i in 10000..48000 {
            assert!((l[i] - src[i - d]).abs() < 1e-3, "at {i}: {} against {}", l[i], src[i - d]);
        }
    }

    #[test]
    fn hum_is_cut_and_the_rest_is_not() {
        for hz in [50.0, 100.0, 250.0] {
            assert!(response("dehum", &[], hz) < -30.0);
        }
        for hz in [75.0, 1000.0] {
            assert!(response("dehum", &[], hz).abs() < 1.0, "{hz}: {}", response("dehum", &[], hz));
        }
    }
}
