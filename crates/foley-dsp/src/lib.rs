//! Sound processing for Foleybench: effects, analysis and generators.
//!
//! Effects run on the audio thread. After they are made, they never allocate,
//! lock or wait.

pub mod analysis;
pub mod color;
pub mod convolve;
pub mod dynamics;
pub mod filter;
pub mod motion;
pub mod rack;
pub mod repair;
pub mod resample;
pub mod restore;
pub mod space;
pub mod stretch;
pub mod synth;

pub use rack::Slot;
use std::sync::LazyLock;

/// The largest number of samples an effect gets at once.
pub const BLOCK: usize = 64;

/// The other signal that can drive a compressor or gate.
pub type Side<'a> = Option<(&'a [f32], &'a [f32])>;

pub trait Fx: Send {
    /// Sets a parameter by its place in the effect's list.
    fn set(&mut self, param: usize, value: f32);
    /// Changes the sound in place. Never more than [`BLOCK`] samples.
    fn run(&mut self, l: &mut [f32], r: &mut [f32], side: Side);
    /// Forgets all past sound, and jumps to the current settings.
    fn reset(&mut self);
    /// Samples of delay this effect adds.
    fn latency(&self) -> usize {
        0
    }
    /// Seconds the effect keeps sounding after its input stops.
    fn tail(&self) -> f32 {
        0.0
    }
    /// How far the level is being turned down, in decibels, for the display.
    fn reduction(&self) -> f32 {
        0.0
    }
    fn tempo(&mut self, _bpm: f32) {}
    /// Gives a convolution the echo of its space. Allocates, so it is called
    /// before the effect reaches the audio thread.
    fn impulse(&mut self, _l: &[f32], _r: &[f32]) {}
    /// Time does not matter: the result goes to a file. Waiting is allowed.
    fn offline(&mut self) {}
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Unit {
    Db,
    Hz,
    Ms,
    Sec,
    Percent,
    Ratio,
    Semitones,
    Degrees,
    Bits,
    None,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub id: &'static str,
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: Unit,
    /// Equal steps multiply instead of add, as suits frequency and time.
    pub log: bool,
    /// Named settings. The value is the index.
    pub choices: &'static [&'static str],
}

fn p(id: &'static str, name: &'static str, min: f32, max: f32, default: f32, unit: Unit) -> Param {
    Param { id, name, min, max, default, unit, log: false, choices: &[] }
}

fn choice(id: &'static str, name: &'static str, choices: &'static [&'static str], default: usize) -> Param {
    Param { id, name, min: 0.0, max: choices.len() as f32 - 1.0, default: default as f32, unit: Unit::None, log: false, choices }
}

impl Param {
    fn log(mut self) -> Self {
        self.log = true;
        self
    }

    pub fn clamp(&self, v: f32) -> f32 {
        if v.is_finite() { v.clamp(self.min, self.max) } else { self.default }
    }
    /// Position from 0 to 1, for knobs and automation lanes.
    pub fn to_unit(&self, v: f32) -> f32 {
        let v = self.clamp(v);
        if self.log { (v / self.min).ln() / (self.max / self.min).ln() } else { (v - self.min) / (self.max - self.min) }
    }
    pub fn from_unit(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        let v = if self.log { self.min * (self.max / self.min).powf(x) } else { self.min + (self.max - self.min) * x };
        if self.choices.is_empty() { v } else { v.round() }
    }

    pub fn text(&self, v: f32) -> String {
        if let Some(c) = self.choices.get(v.round().max(0.0) as usize) {
            return c.to_string();
        }
        match self.unit {
            Unit::Db => format!("{v:+.1} dB"),
            Unit::Hz if v >= 1000.0 => format!("{:.2} kHz", v / 1000.0),
            Unit::Hz if v < 10.0 => format!("{v:.2} Hz"),
            Unit::Hz => format!("{v:.0} Hz"),
            Unit::Ms if v >= 1000.0 => format!("{:.2} s", v / 1000.0),
            Unit::Ms if v < 10.0 => format!("{v:.1} ms"),
            Unit::Ms => format!("{v:.0} ms"),
            Unit::Sec => format!("{v:.2} s"),
            Unit::Percent => format!("{:.0} %", v * 100.0),
            Unit::Ratio => format!("{v:.1} : 1"),
            Unit::Semitones => format!("{v:+.1} st"),
            Unit::Degrees => format!("{v:.0}°"),
            Unit::Bits => format!("{v:.1} bit"),
            Unit::None => format!("{v:.2}"),
        }
    }

    /// Reads what a person might type, with or without the unit.
    pub fn parse(&self, text: &str) -> Option<f32> {
        let t = text.trim().to_lowercase();
        if let Some(i) = self.choices.iter().position(|c| c.to_lowercase() == t) {
            return Some(i as f32);
        }
        let digits: String = t.chars().take_while(|c| c.is_ascii_digit() || "+-.".contains(*c)).collect();
        let n: f32 = digits.parse().ok()?;
        let rest = t[digits.len()..].trim();
        let v = match (self.unit, rest) {
            (Unit::Percent, _) => n / 100.0,
            (Unit::Hz, r) if r.starts_with('k') => n * 1000.0,
            (Unit::Ms, "s") => n * 1000.0,
            (Unit::Sec, "ms") => n / 1000.0,
            _ => n,
        };
        Some(self.clamp(v))
    }
}

pub type Preset = (&'static str, &'static [(&'static str, f32)]);

/// Everything about a kind of effect except its state.
pub struct Spec {
    pub kind: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub help: &'static str,
    pub params: Vec<Param>,
    pub presets: &'static [Preset],
    /// Can listen to another track.
    pub side: bool,
    pub make: Make,
}

/// How an effect comes into being.
pub enum Make {
    Own(fn(f32) -> Box<dyn Fx>),
    Other(Box<dyn Fn(f32) -> Box<dyn Fx> + Send + Sync>),
}

impl Spec {
    /// Makes the effect with every parameter at its default.
    pub fn make(&self, rate: f32) -> Box<dyn Fx> {
        let mut fx = match &self.make {
            Make::Own(f) => f(rate),
            Make::Other(f) => f(rate),
        };
        for (i, p) in self.params.iter().enumerate() {
            fx.set(i, p.default);
        }
        fx.reset();
        fx
    }
    pub fn index(&self, id: &str) -> Option<usize> {
        self.params.iter().position(|p| p.id == id)
    }
}

static SPECS: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    let mut v = filter::specs();
    v.extend(dynamics::specs());
    v.extend(space::specs());
    v.extend(convolve::specs());
    v.extend(color::specs());
    v.extend(motion::specs());
    v.extend(repair::specs());
    v.extend(restore::specs());
    v
});

/// Effects that were added while the program runs, such as plugins.
static MORE: std::sync::RwLock<Vec<&'static Spec>> = std::sync::RwLock::new(vec![]);

/// Adds an effect for the rest of the program's life.
pub fn register(s: Spec) {
    if let Ok(mut m) = MORE.write()
        && !m.iter().any(|x| x.kind == s.kind)
    {
        m.push(Box::leak(Box::new(s)));
    }
}
/// Effects from [`register`], by name.
pub fn more() -> Vec<&'static Spec> {
    let mut v = MORE.read().map(|m| m.clone()).unwrap_or_default();
    v.sort_by_key(|s| s.name.to_lowercase());
    v
}

/// All built-in effects, in menu order.
pub fn specs() -> &'static [Spec] {
    &SPECS
}

pub fn spec(kind: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.kind == kind).or_else(|| MORE.read().ok()?.iter().find(|s| s.kind == kind).copied())
}

/// Moves to a new value over about 10 ms, so changes do not click.
#[derive(Copy, Clone, Debug, Default)]
pub struct Smooth {
    now: f32,
    to: f32,
}

impl Smooth {
    pub fn new(v: f32) -> Self {
        Smooth { now: v, to: v }
    }
    pub fn set(&mut self, v: f32) {
        self.to = v;
    }
    pub fn jump(&mut self) {
        self.now = self.to;
    }
    pub fn target(&self) -> f32 {
        self.to
    }
    pub fn value(&self) -> f32 {
        self.now
    }
    /// One sample further. `k` comes from [`smooth_k`].
    #[inline]
    pub fn next(&mut self, k: f32) -> f32 {
        self.now += (self.to - self.now) * k;
        self.now
    }
    /// A whole block further.
    pub fn skip(&mut self, n: usize, k: f32) -> f32 {
        let d = self.to - self.now;
        if d.abs() < 1e-5 * self.to.abs().max(1e-3) {
            self.now = self.to;
        } else {
            self.now += d * (1.0 - (1.0 - k).powi(n as i32));
        }
        self.now
    }
}

/// How far per sample to approach a value to get there in about `ms`.
pub fn smooth_k(ms: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) * 0.001 * rate)).exp()
}

pub fn db(gain: f32) -> f32 {
    20.0 * gain.max(1e-9).log10()
}
pub fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Small repeatable random numbers.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn bits(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// From 0 to 1.
    pub fn unit(&mut self) -> f32 {
        (self.bits() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// From -1 to 1.
    pub fn both(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

/// A delay line of fixed size that can be read between samples.
#[derive(Clone)]
pub struct Line {
    buf: Vec<f32>,
    at: usize,
}

impl Line {
    pub fn new(len: usize) -> Self {
        Line { buf: vec![0.0; (len + 4).next_power_of_two()], at: 0 }
    }
    #[inline]
    pub fn push(&mut self, x: f32) {
        self.at = (self.at + 1) & (self.buf.len() - 1);
        self.buf[self.at] = x;
    }
    /// The sample from `n` pushes ago. 0 is the newest.
    #[inline]
    pub fn get(&self, n: usize) -> f32 {
        self.buf[self.at.wrapping_sub(n) & (self.buf.len() - 1)]
    }
    /// Reads between samples with a cubic curve. `d` must be at least 1.
    #[inline]
    pub fn read(&self, d: f32) -> f32 {
        let d = d.clamp(1.0, (self.buf.len() - 3) as f32);
        let i = d as usize;
        let f = d - i as f32;
        cubic(self.get(i - 1), self.get(i), self.get(i + 1), self.get(i + 2), f)
    }
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// The curve through `b` and `c` at `x` from 0 to 1.
#[inline]
pub fn cubic(a: f32, b: f32, c: f32, d: f32, x: f32) -> f32 {
    b + 0.5 * x * (c - a + x * (2.0 * a - 5.0 * b + 4.0 * c - d + x * (3.0 * (b - c) + d - a)))
}

#[cfg(test)]
pub mod test {
    use super::*;

    pub const RATE: f32 = 48000.0;

    pub fn sine(hz: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64).sin() as f32 * amp).collect()
    }
    pub fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| *v as f64 * *v as f64).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
    }
    pub fn run(fx: &mut dyn Fx, l: &mut [f32], r: &mut [f32], block: usize) {
        for (a, b) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
            fx.run(a, b, None);
        }
    }
    pub fn make(kind: &str, set: &[(&str, f32)]) -> Box<dyn Fx> {
        let s = spec(kind).unwrap_or_else(|| panic!("no effect {kind}"));
        let mut fx = s.make(RATE);
        for (id, v) in set {
            fx.set(s.index(id).unwrap_or_else(|| panic!("no {id}")), *v);
        }
        fx.reset();
        fx
    }
    /// Level change in decibels of a steady sine.
    pub fn response(kind: &str, set: &[(&str, f32)], hz: f32) -> f32 {
        let mut fx = make(kind, set);
        let mut l = sine(hz, 0.1, 48000);
        let mut r = l.clone();
        run(&mut *fx, &mut l, &mut r, 64);
        db(rms(&l[24000..]) / (0.1 / 2f32.sqrt()))
    }

    /// Rules every effect must follow, whatever it does.
    #[test]
    fn every_effect_behaves() {
        let mut rng = Rng::new(7);
        for s in specs() {
            let ids: std::collections::HashSet<_> = s.params.iter().map(|p| p.id).collect();
            assert_eq!(ids.len(), s.params.len(), "{}: names repeat", s.kind);
            for (name, set) in s.presets {
                for (id, v) in *set {
                    let p = &s.params[s.index(id).unwrap_or_else(|| panic!("{} preset {name}: no {id}", s.kind))];
                    assert!(*v >= p.min && *v <= p.max, "{} preset {name}: {id} out of range", s.kind);
                }
            }
            // Silence in, silence out.
            let mut fx = s.make(RATE);
            let (mut l, mut r) = (vec![0.0; 48000], vec![0.0; 48000]);
            run(&mut *fx, &mut l, &mut r, 64);
            assert!(rms(&l) < 1e-4, "{}: makes sound from silence ({})", s.kind, rms(&l));
            // Random settings on a loud signal, changed while running.
            for trial in 0..6 {
                let mut fx = s.make(RATE);
                fx.tempo(97.0);
                let n = 48000;
                let mut l: Vec<f32> = (0..n).map(|_| rng.both()).collect();
                let mut r: Vec<f32> = (0..n).map(|_| rng.both()).collect();
                for (k, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
                    if k % 40 == 0 {
                        for (i, p) in s.params.iter().enumerate() {
                            fx.set(
                                i,
                                p.from_unit(if trial == 0 {
                                    1.0
                                } else if trial == 1 {
                                    0.0
                                } else {
                                    rng.unit()
                                }),
                            );
                        }
                    }
                    fx.run(a, b, None);
                }
                let peak = l.iter().chain(&r).fold(0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { f32::INFINITY });
                assert!(peak < 3e4, "{}: runs away, peak {peak}", s.kind);
            }
        }
    }

    /// A slider must not make zipper noise or clicks.
    #[test]
    fn moving_a_parameter_does_not_click() {
        for (kind, id) in
            [("gain", "gain"), ("filter", "cutoff"), ("eq", "g3"), ("width", "width"), ("tone", "bass"), ("saturate", "drive")]
        {
            let s = spec(kind).unwrap();
            let i = s.index(id).unwrap();
            let p = &s.params[i];
            let mut fx = s.make(RATE);
            let mut l = sine(200.0, 0.25, 48000);
            let mut r = l.clone();
            for (k, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
                if k == 300 {
                    fx.set(i, p.from_unit(0.35));
                }
                if k == 500 {
                    fx.set(i, p.from_unit(0.6));
                }
                fx.run(a, b, None);
            }
            // The third difference of a click is large; of a slow sine it is tiny.
            let jump = l[1000..].windows(4).map(|w| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.02, "{kind}.{id}: jump {jump}");
        }
    }

    #[test]
    fn values_can_be_written_and_read() {
        let s = spec("eq").unwrap();
        let f = &s.params[s.index("f3").unwrap()];
        assert_eq!(f.text(1500.0), "1.50 kHz");
        assert_eq!(f.parse("1.5k"), Some(1500.0));
        assert_eq!(f.parse("250 hz"), Some(250.0));
        assert!((f.from_unit(f.to_unit(440.0)) - 440.0).abs() < 0.1);
        assert_eq!(p("a", "a", 0.0, 1.0, 0.0, Unit::Percent).parse("35%"), Some(0.35));
        assert_eq!(f.parse("abc"), None);
    }
}
