//! Sounds made from nothing: whooshes, impacts, risers and interface clicks.
//!
//! These are original and free of any licence questions.

use crate::{Fx, Rng, db, filter::*, gain, resample, spec};
use std::f32::consts::TAU;

pub type Stereo = (Vec<f32>, Vec<f32>);

/// What to make. All amounts go from 0 to 1.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Recipe {
    pub kind: Sound,
    pub secs: f32,
    /// Low and heavy, to high and light.
    pub pitch: f32,
    /// Dull to sharp.
    pub bright: f32,
    /// Where the loudest moment falls.
    pub peak: f32,
    /// How much room follows the sound.
    pub space: f32,
    /// Moves from left to right.
    pub sweep: f32,
    /// Another number gives another take of the same idea.
    pub seed: u64,
}

macro_rules! sounds {
    ($($id:ident $name:literal $group:literal $secs:literal $pitch:literal $bright:literal $peak:literal $space:literal $sweep:literal;)*) => {
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
        pub enum Sound { $($id),* }
        impl Sound {
            pub const ALL: &'static [Sound] = &[$(Sound::$id),*];
            pub fn name(self) -> &'static str { match self { $(Sound::$id => $name),* } }
            pub fn group(self) -> &'static str { match self { $(Sound::$id => $group),* } }
            /// Good settings to start from.
            pub fn recipe(self) -> Recipe {
                match self { $(Sound::$id => Recipe { kind: self, secs: $secs, pitch: $pitch, bright: $bright, peak: $peak, space: $space, sweep: $sweep, seed: 1 }),* }
            }
        }
    };
}

sounds! {
    Whoosh "Whoosh" "Movement" 0.9 0.45 0.5 0.55 0.15 0.6;
    Swish "Swish" "Movement" 0.3 0.75 0.75 0.4 0.0 0.5;
    Heavy "Heavy whoosh" "Movement" 1.4 0.15 0.35 0.6 0.25 0.5;
    Air "Airy pass" "Movement" 1.2 0.7 0.9 0.5 0.3 0.8;
    Riser "Riser" "Build-up" 3.0 0.4 0.6 1.0 0.2 0.0;
    Reverse "Reverse swell" "Build-up" 1.6 0.5 0.6 1.0 0.0 0.0;
    Downer "Downer" "Build-up" 2.0 0.5 0.5 0.0 0.3 0.0;
    Impact "Impact" "Hits" 1.6 0.2 0.4 0.0 0.4 0.0;
    Boom "Deep boom" "Hits" 3.0 0.1 0.2 0.0 0.5 0.0;
    Thud "Thud" "Hits" 0.35 0.3 0.25 0.0 0.05 0.0;
    Slam "Metal slam" "Hits" 1.8 0.4 0.8 0.0 0.35 0.0;
    Snap "Snap" "Hits" 0.12 0.6 0.8 0.0 0.1 0.0;
    Click "Click" "Interface" 0.03 0.6 0.7 0.0 0.0 0.0;
    Tick "Tick" "Interface" 0.015 0.85 0.9 0.0 0.0 0.0;
    Pop "Pop" "Interface" 0.09 0.5 0.4 0.0 0.0 0.0;
    Bubble "Bubble" "Interface" 0.14 0.55 0.3 0.0 0.05 0.0;
    Toggle "Toggle" "Interface" 0.09 0.6 0.6 0.0 0.0 0.0;
    Type "Key press" "Interface" 0.07 0.45 0.55 0.0 0.0 0.0;
    Chime "Chime" "Notices" 1.4 0.6 0.6 0.0 0.3 0.0;
    Success "Success" "Notices" 1.0 0.55 0.5 0.0 0.25 0.0;
    Error "Error" "Notices" 0.45 0.35 0.5 0.0 0.05 0.0;
    Notify "Notification" "Notices" 0.7 0.65 0.6 0.0 0.2 0.0;
    Glitch "Glitch" "Texture" 0.5 0.5 0.8 0.0 0.0 0.3;
    Zap "Zap" "Texture" 0.35 0.7 0.8 0.0 0.1 0.0;
    Shimmer "Shimmer" "Texture" 2.0 0.8 0.8 0.4 0.5 0.3;
    Drone "Drone" "Texture" 6.0 0.15 0.3 0.5 0.4 0.2;
    Wind "Wind" "Texture" 6.0 0.4 0.4 0.5 0.1 0.4;
    Rain "Rain" "Texture" 6.0 0.6 0.7 0.5 0.1 0.0;
}

/// Rises to 1 at `peak` and falls again, both from 0 to 1.
fn arc(x: f32, peak: f32, up: f32, down: f32) -> f32 {
    let y = if x < peak { (x / peak.max(1e-3)).powf(up) } else { ((1.0 - x) / (1.0 - peak).max(1e-3)).max(0.0).powf(down) };
    (y * std::f32::consts::FRAC_PI_2).sin()
}

/// The pitch of something passing: it climbs to `top` at `peak`, then falls
/// faster and ends lower than it began.
fn pass(x: f32, peak: f32, from: f32, top: f32, to: f32) -> f32 {
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
    if x < peak {
        from * (top / from).powf(smooth(x / peak).powf(1.4))
    } else {
        top * (to / top).powf(smooth((x - peak) / (1.0 - peak).max(1e-3)).powf(0.75))
    }
}

fn lerp(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}

/// Noise with equal energy in every octave, like wind or surf.
struct Pink([f32; 3], Rng);

impl Pink {
    fn next(&mut self) -> f32 {
        let w = self.1.both();
        self.0[0] = 0.99765 * self.0[0] + w * 0.099_046;
        self.0[1] = 0.963 * self.0[1] + w * 0.296_516_4;
        self.0[2] = 0.57 * self.0[2] + w * 1.052_691_3;
        (self.0[0] + self.0[1] + self.0[2] + w * 0.1848) * 0.2
    }
}

struct Maker {
    rate: f32,
    n: usize,
    l: Vec<f32>,
    r: Vec<f32>,
    rng: Rng,
}

impl Maker {
    fn add(&mut self, at: f32, pan: f32, mut f: impl FnMut(f32) -> f32) {
        let from = (at * self.rate) as usize;
        let (a, b) = (((1.0 - pan) * 0.5).sqrt() * 1.414, ((1.0 + pan) * 0.5).sqrt() * 1.414);
        for i in from..self.n {
            let v = f((i - from) as f32 / self.rate);
            self.l[i] += v * a;
            self.r[i] += v * b;
        }
    }

    /// Moving filtered noise, the heart of every whoosh. `tone` and `level` get
    /// a position from 0 to 1.
    fn noise(&mut self, q: f32, sweep: f32, tone: impl Fn(f32) -> f32, level: impl Fn(f32) -> f32) {
        for side in 0..2 {
            let mut pink = Pink([0.0; 3], Rng::new(self.rng.bits()));
            let mut s = [Svf::default(); 4];
            // Air is never steady: a slow, uneven flutter.
            let (f1, f2, p1, p2) = (5.0 + 4.0 * self.rng.unit(), 11.0 + 6.0 * self.rng.unit(), self.rng.unit(), self.rng.unit());
            let n = self.n;
            let out = if side == 0 { &mut self.l } else { &mut self.r };
            let (mut c, mut hp) = (Coef::default(), Coef::default());
            for (i, o) in out.iter_mut().enumerate() {
                let x = i as f32 / n as f32;
                if i % 16 == 0 {
                    c = Coef::new(Kind::BandPass, tone(x), q, 0.0, self.rate);
                    // Without this the lows stay put and hide the movement.
                    hp = Coef::new(Kind::HighPass, tone(x) * 0.5, 0.7, 0.0, self.rate);
                }
                let v = pink.next();
                let y = s[0].next(&c, v);
                let y = y * 0.5 + s[1].next(&c, y) * 0.8;
                let y = s[2].next(&hp, y);
                let y = s[3].next(&hp, y);
                let t = i as f32 / self.rate;
                let y = y * (1.0 + 0.16 * ((t * f1 + p1) * TAU).sin() + 0.09 * ((t * f2 + p2) * TAU).sin());
                let pan = (x * 2.0 - 1.0) * sweep * if side == 0 { -1.0 } else { 1.0 };
                *o += y * level(x) * (0.5 + 0.5 * pan).max(0.0).sqrt() * 1.6;
            }
        }
    }

    /// A struck object: tones that die away, high ones faster.
    fn struck(&mut self, at: f32, base: f32, ratios: &[f32], decay: f32, level: f32) {
        for (i, r) in ratios.iter().enumerate() {
            let hz = base * r * (1.0 + self.rng.both() * 0.004);
            if hz > self.rate * 0.45 {
                continue;
            }
            let (amp, d) = (level / (1.0 + i as f32 * 0.7), decay / (1.0 + i as f32 * 0.55));
            let phase = self.rng.unit();
            let pan = self.rng.both() * 0.4 * (i as f32 / ratios.len() as f32);
            self.add(at, pan, |t| ((t * hz + phase) * TAU).sin() * amp * (-t / d).exp() * (t * 2000.0).min(1.0));
        }
    }

    /// A tone that slides from one pitch to another, for booms, pops and zaps.
    fn slide(&mut self, at: f32, from: f32, to: f32, fall: f32, decay: f32, level: f32) {
        let mut phase = 0.0f32;
        let rate = self.rate;
        self.add(at, 0.0, |t| {
            let hz = to + (from - to) * (-t / fall).exp();
            phase = (phase + hz / rate).fract();
            (phase * TAU).sin() * level * (-t / decay).exp() * (t * 1500.0).min(1.0)
        });
    }

    fn burst(&mut self, at: f32, hz: f32, q: f32, decay: f32, level: f32) {
        let c = Coef::new(Kind::BandPass, hz, q, 0.0, self.rate);
        for side in 0..2 {
            let mut rng = Rng::new(self.rng.bits());
            let mut s = Svf::default();
            let from = (at * self.rate) as usize;
            let rate = self.rate;
            let out = if side == 0 { &mut self.l } else { &mut self.r };
            for (i, o) in out.iter_mut().enumerate().skip(from) {
                let t = (i - from) as f32 / rate;
                *o += s.next(&c, rng.both()) * level * (-t / decay).exp() * (t * 4000.0).min(1.0);
            }
        }
    }

    fn effect(&mut self, kind: &str, set: &[(&str, f32)], mix: f32) {
        let Some(s) = spec(kind) else { return };
        let mut fx: Box<dyn Fx> = s.make(self.rate);
        for (id, v) in set {
            if let Some(i) = s.index(id) {
                fx.set(i, *v);
            }
        }
        fx.reset();
        for (l, r) in self.l.chunks_mut(crate::BLOCK).zip(self.r.chunks_mut(crate::BLOCK)) {
            let (dl, dr) = (l.to_vec(), r.to_vec());
            fx.run(l, r, None);
            for i in 0..l.len() {
                l[i] = lerp(dl[i], l[i], mix);
                r[i] = lerp(dr[i], r[i], mix);
            }
        }
    }
}

/// Makes a sound at a sample rate. The same recipe always gives the same sound.
pub fn make(p: &Recipe, rate: u32) -> Stereo {
    let rate = rate as f32;
    let secs = p.secs.clamp(0.005, 60.0);
    let body = (secs * rate) as usize;
    let tail = if p.space > 0.01 { ((0.4 + p.space * 2.5) * rate) as usize } else { 0 };
    let n = body;
    let mut m = Maker { rate, n, l: vec![0.0; n], r: vec![0.0; n], rng: Rng::new(p.seed.wrapping_add(p.kind as u64 * 977)) };
    // From two octaves below to two above.
    let shift = ((p.pitch - 0.5) * 4.0).exp2();
    let bright = ((p.bright - 0.5) * 4.0).exp2();
    let peak = p.peak.clamp(0.02, 0.98);
    let wob = m.rng.unit() * 0.3 + 0.85;
    use Sound::*;
    match p.kind {
        Whoosh | Swish | Air | Heavy => {
            let (from, q) = match p.kind {
                Swish => (700.0, 1.5),
                Air => (900.0, 0.8),
                Heavy => (170.0, 1.3),
                _ => (320.0, 1.5),
            };
            let from = from * shift * wob;
            let top = (from * (1.7 + 2.1 * p.bright).exp2()).min(15_000.0);
            m.noise(q, p.sweep, |x| pass(x, peak, from, top, from * 0.7), |x| arc(x, peak, 2.6, 1.8));
            // A second, narrower band an octave below gives it a body.
            m.noise(q * 2.2, p.sweep * 0.7, |x| pass(x, peak, from * 0.55, top * 0.45, from * 0.35), |x| arc(x, peak, 3.2, 2.0) * 0.8);
            if p.kind == Air {
                // Breath above everything.
                m.noise(0.6, p.sweep, |x| pass(x, peak, 5_000.0, 11_000.0, 4_000.0), |x| arc(x, peak, 2.0, 1.5) * 0.35);
            }
            if p.kind == Heavy {
                let hz = 52.0 * shift.max(0.85);
                m.add(0.0, 0.0, |t| (t * hz * TAU).sin() * 0.11 * arc(t / secs, peak, 3.0, 2.0));
            }
        }
        Riser | Downer => {
            let up = p.kind == Riser;
            let way = move |x: f32| if up { x } else { 1.0 - x };
            m.noise(1.4, 0.0, |x| 250.0 * shift * (1.0 + 24.0 * bright * way(x).powf(2.2)), |x| way(x).powf(1.6) * 0.8);
            for (k, detune) in [(0, 1.0), (1, 1.006), (2, 0.994), (3, 1.5)] {
                let mut ph = k as f32 * 0.21;
                let base = 110.0 * shift * detune;
                m.add(0.0, [0.0, -0.6, 0.6, 0.0][k], |t| {
                    let x = way(t / secs);
                    ph = (ph + base * (x * 2.0).exp2() / rate).fract();
                    let trem = 0.75 + 0.25 * (t * (3.0 + 14.0 * x) * TAU).sin();
                    ((ph * TAU).sin() + 0.4 * (ph * 2.0 * TAU).sin()) * 0.13 * x.powf(1.3) * trem
                });
            }
        }
        Reverse => {
            m.struck(0.0, 220.0 * shift, &[1.0, 1.51, 2.02, 2.76, 3.9, 5.1], secs * 0.35, 0.3);
            m.burst(0.0, 2600.0 * bright, 0.5, secs * 0.25, 0.7);
            m.effect("reverb", &[("decay", secs * 1.2), ("size", 1.2)], 0.6);
            for ch in [&mut m.l, &mut m.r] {
                ch.reverse();
                ch.iter_mut().enumerate().for_each(|(i, v)| *v *= (i as f32 / n as f32).powf(1.5));
            }
        }
        Impact | Boom | Thud | Slam => {
            let d = secs * 0.28;
            let low = 58.0 * shift.sqrt().max(0.62) * wob;
            m.slide(0.0, low * 4.5, low, 0.03, d, 1.0);
            m.burst(0.0, 1800.0 * bright, 0.6, 0.02 + 0.02 * p.bright, 0.9);
            m.burst(0.004, 320.0 * shift, 0.8, d * 0.4, 0.7);
            if p.kind == Slam {
                m.struck(0.002, 190.0 * shift, &[1.0, 1.59, 2.14, 2.3, 2.65, 2.92, 3.5, 4.06, 5.4, 6.8], secs * 0.35, 0.45);
            }
            if p.kind == Boom {
                // Lower than this, most speakers stay silent and only headroom is lost.
                m.slide(0.01, low * 1.7, (low * 0.6).max(36.0), 0.5, secs * 0.4, 0.8);
            }
            m.effect("saturate", &[("drive", 9.0)], 0.8);
        }
        Snap | Click | Tick => {
            let hz = match p.kind {
                Tick => 4200.0,
                Click => 2400.0,
                _ => 1700.0,
            } * shift
                * wob;
            m.burst(0.0, hz * bright.sqrt(), 1.5, secs * 0.12, 0.9);
            m.struck(0.0, hz, &[1.0, 1.7, 2.6], secs * 0.16, 0.5);
            if p.kind == Snap {
                m.burst(0.006, hz * 0.8, 2.0, secs * 0.2, 0.7);
            }
        }
        Pop | Bubble => {
            let hz = 420.0 * shift * wob;
            let (a, b) = if p.kind == Pop { (hz * 0.5, hz * 1.4) } else { (hz * 0.8, hz * 2.6) };
            m.slide(0.0, a, b, secs * 0.35, secs * 0.22, 0.9);
            m.burst(0.0, 3000.0 * bright, 0.8, 0.002, 0.25 * p.bright);
        }
        Toggle => {
            let hz = 1500.0 * shift * wob;
            m.struck(0.0, hz, &[1.0, 2.4], secs * 0.08, 0.6);
            m.struck(secs * 0.45, hz * 1.35, &[1.0, 2.4], secs * 0.1, 0.8);
        }
        Type => {
            m.burst(0.0, 2600.0 * bright * wob, 1.2, 0.004, 0.8);
            m.struck(0.001, 340.0 * shift * wob, &[1.0, 2.3, 4.1], 0.012, 0.6);
            m.burst(secs * 0.6, 3400.0 * bright, 1.2, 0.003, 0.25);
        }
        Chime | Notify | Success | Error => {
            let hz = 880.0 * shift;
            let bell = [1.0, 2.0, 2.997, 4.21, 5.43];
            let k = 1 + (p.bright * 4.0) as usize;
            match p.kind {
                Chime => m.struck(0.0, hz, &bell[..k], secs * 0.28, 0.6),
                Notify => {
                    m.struck(0.0, hz, &bell[..k], secs * 0.2, 0.5);
                    m.struck(0.11, hz * 1.335, &bell[..k], secs * 0.28, 0.6);
                }
                Success => {
                    for (i, r) in [1.0, 1.2599, 1.4983, 2.0].into_iter().enumerate() {
                        m.struck(i as f32 * secs * 0.08, hz * 0.6 * r, &bell[..k], secs * 0.22, 0.45);
                    }
                }
                _ => {
                    for (at, r) in [(0.0, 1.0), (secs * 0.42, 0.794)] {
                        for d in [1.0, 1.013] {
                            m.struck(at, hz * 0.5 * r * d, &[1.0, 3.0, 5.0, 7.0], secs * 0.16, 0.4);
                        }
                    }
                }
            }
        }
        Glitch => {
            let mut at = 0.0;
            while at < secs * 0.92 {
                let len = 0.008 + m.rng.unit() * 0.05;
                let hz = 200.0 * shift * (m.rng.unit() * 4.5).exp2();
                let (kind, lvl, pan) = (m.rng.unit(), 0.3 + 0.5 * m.rng.unit(), m.rng.both() * p.sweep);
                let mut rng = Rng::new(m.rng.bits());
                let mut held = 0.0;
                m.add(at, pan, |t| {
                    if t > len {
                        return 0.0;
                    }
                    let edge = (t * 3000.0).min((len - t) * 3000.0).clamp(0.0, 1.0);
                    let s = if kind < 0.4 {
                        if (t * hz).fract() < 0.5 { 0.6 } else { -0.6 }
                    } else if kind < 0.7 {
                        if (t * hz * 4.0).fract() < hz * 4.0 / rate {
                            held = rng.both()
                        }
                        held
                    } else {
                        ((t * hz * (1.0 + t * 40.0)).fract() * TAU).sin()
                    };
                    s * lvl * edge
                });
                at += len + if m.rng.unit() < 0.4 { m.rng.unit() * 0.06 } else { 0.0 };
            }
            m.effect("filter", &[("type", 0.0), ("cutoff", (9000.0 * bright).min(20000.0))], 1.0);
        }
        Zap => {
            let hz = 160.0 * shift;
            let mut ph = 0.0f32;
            let mut rng = Rng::new(m.rng.bits());
            m.add(0.0, 0.0, |t| {
                let f = hz * (1.0 + 28.0 * (-t / (secs * 0.12)).exp()) * (1.0 + 0.25 * rng.both());
                ph = (ph + f / rate).fract();
                (ph * 2.0 - 1.0) * 0.6 * (-t / (secs * 0.25)).exp() * (t * 2000.0).min(1.0)
            });
            m.effect("filter", &[("type", 0.0), ("cutoff", (7000.0 * bright).min(20000.0)), ("res", 2.0)], 1.0);
        }
        Shimmer => {
            let scale = [1.0, 1.125, 1.25, 1.5, 1.6667, 2.0, 2.25, 2.5, 3.0];
            for _ in 0..(secs * 26.0) as usize {
                let x = m.rng.unit();
                let at = x * secs * 0.95;
                let hz = 1046.5 * shift * scale[(m.rng.unit() * 8.99) as usize];
                let pan = m.rng.both() * 0.8;
                let lvl = 0.12 * arc(x, peak, 1.0, 1.0) * (0.4 + 0.6 * m.rng.unit());
                let d = 0.08 + 0.25 * m.rng.unit();
                m.add(at, pan, |t| {
                    ((t * hz * TAU).sin() + 0.3 * (t * hz * 2.76 * TAU).sin()) * lvl * (-t / d).exp() * (t * 500.0).min(1.0)
                });
            }
        }
        Drone => {
            for k in 0..7 {
                let hz = 55.0 * shift.max(0.4) * [1.0, 1.003, 1.5, 2.0, 2.007, 3.0, 4.01][k];
                let (slow, ph, pan) = (0.05 + m.rng.unit() * 0.2, m.rng.unit(), m.rng.both() * 0.7);
                let lvl = 0.35 / (1.0 + k as f32 * (1.2 - p.bright));
                m.add(0.0, pan, |t| {
                    ((t * hz).fract() * TAU).sin() * lvl * (0.6 + 0.4 * ((t * slow + ph) * TAU).sin()) * arc(t / secs, 0.5, 0.5, 0.5)
                });
            }
            m.noise(0.7, 0.0, |_| 180.0 * shift, |x| 0.25 * arc(x, 0.5, 0.5, 0.5));
        }
        Wind => {
            let (a, b) = (m.rng.unit() * TAU, m.rng.unit() * TAU);
            let gust = move |x: f32| 0.55 + 0.3 * (x * secs * 0.9 + a).sin() + 0.15 * (x * secs * 2.3 + b).sin();
            m.noise(
                1.8,
                p.sweep * 0.3,
                |x| 420.0 * shift * (0.5 + 1.2 * gust(x)) * bright.sqrt(),
                |x| gust(x).max(0.05) * arc(x, 0.5, 0.25, 0.25),
            );
            m.noise(4.0, 0.0, |x| 900.0 * shift * (0.6 + gust(x)), |x| 0.3 * gust(x).max(0.0).powi(2) * arc(x, 0.5, 0.25, 0.25));
        }
        Rain => {
            m.noise(0.5, 0.0, |_| 4200.0 * bright.sqrt(), |x| 0.35 * arc(x, 0.5, 0.2, 0.2));
            for _ in 0..(secs * 90.0) as usize {
                let x = m.rng.unit();
                let hz = 1800.0 * shift * (0.6 + 1.8 * m.rng.unit());
                let (pan, lvl) = (m.rng.both() * 0.9, 0.12 * m.rng.unit().powi(3) * arc(x, 0.5, 0.2, 0.2));
                m.add(x * secs, pan, |t| if t > 0.03 { 0.0 } else { (t * hz * (1.0 + t * 9.0) * TAU).sin() * lvl * (-t / 0.004).exp() });
            }
        }
    }
    // Struck things die away on their own time. The room may go on, the body may
    // not stop on an edge.
    if matches!(p.kind.group(), "Hits" | "Notices" | "Interface") || p.kind == Zap {
        let from = n * 45 / 100;
        for i in from..n {
            let x = (i - from) as f32 / (n - from) as f32;
            let g = (1.0 - x).powi(2) * (1.0 + 2.0 * x);
            m.l[i] *= g;
            m.r[i] *= g;
        }
    }
    // Nothing may start or stop on a jump.
    let edge = ((rate * 0.004) as usize).min(n / 4).max(1);
    let head = if p.peak < 0.02 { 8 } else { edge };
    for ch in [&mut m.l, &mut m.r] {
        for (i, v) in ch.iter_mut().enumerate().take(head) {
            *v *= i as f32 / head as f32;
        }
        for i in 0..edge {
            ch[n - 1 - i] *= i as f32 / edge as f32;
        }
    }
    if tail > 0 {
        m.n += tail;
        m.l.resize(n + tail, 0.0);
        m.r.resize(n + tail, 0.0);
        let set = [("decay", 0.3 + p.space * 3.0), ("size", 0.4 + p.space), ("pre", 5.0), ("damp", 3000.0 + 9000.0 * p.bright)];
        let (dry_l, dry_r) = (m.l.clone(), m.r.clone());
        m.effect("reverb", &set, 1.0);
        for i in 0..m.n {
            let end = ((m.n - i) as f32 / (rate * 0.15)).min(1.0);
            m.l[i] = dry_l[i] + m.l[i] * p.space * 0.8 * end;
            m.r[i] = dry_r[i] + m.r[i] * p.space * 0.8 * end;
        }
    }
    level(&mut m.l, &mut m.r, -3.0);
    (m.l, m.r)
}

/// Brings the highest peak to a level.
pub fn level(l: &mut [f32], r: &mut [f32], to_db: f32) {
    let peak = l.iter().chain(r.iter()).fold(0f32, |m, v| m.max(v.abs()));
    if db(peak) > -90.0 {
        let g = gain(to_db) / peak;
        l.iter_mut().chain(r.iter_mut()).for_each(|v| *v *= g);
    }
}

/// A slightly different version of a recording, so repeats do not sound copied.
pub fn vary(l: &[f32], r: &[f32], seed: u64, amount: f32) -> Stereo {
    let mut rng = Rng::new(seed);
    let speed = (rng.both() * amount * 0.12).exp2() as f64;
    let tilt = rng.both() * amount * 4.0;
    let level = gain(rng.both() * amount * 1.5);
    let mut out = (resample::resample(l, 1.0 / speed), resample::resample(r, 1.0 / speed));
    let c = Coef::new(Kind::HighShelf, 2500.0, 0.6, tilt, 48000.0);
    for ch in [&mut out.0, &mut out.1] {
        let mut s = Svf::default();
        ch.iter_mut().for_each(|v| *v = s.next(&c, *v) * level);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::features;

    #[test]
    fn every_sound_is_clean_and_repeatable() {
        for s in Sound::ALL {
            let r = s.recipe();
            let (l, rr) = make(&r, 48000);
            let peak = l.iter().chain(&rr).fold(0f32, |m, v| if v.is_finite() { m.max(v.abs()) } else { 9.0 });
            assert!((db(peak) + 3.0).abs() < 0.1, "{s:?}: peak {}", db(peak));
            assert!(l[0].abs() < 0.01 && l[l.len() - 1].abs() < 0.01, "{s:?}: starts or ends on a jump");
            let mean = l.iter().sum::<f32>() / l.len() as f32;
            assert!(mean.abs() < 0.03, "{s:?}: off centre by {mean}");
            if s.group() != "Texture" {
                assert_eq!(make(&r, 48000).0, l, "{s:?}: not repeatable");
                assert_ne!(make(&Recipe { seed: 2, ..r }, 48000).0, l, "{s:?}: seed does nothing");
            }
        }
    }

    /// Where most of the energy lies around a moment, in hertz.
    fn pitch_at(x: &[f32], at: f32) -> f32 {
        let i = (x.len() as f32 * at) as usize;
        features(&x[i.saturating_sub(1500)..(i + 1500).min(x.len())], 48000.0).bright
    }

    #[test]
    fn a_whoosh_climbs_and_then_falls_lower() {
        for k in [Sound::Whoosh, Sound::Swish, Sound::Heavy] {
            let x = make(&Recipe { space: 0.0, sweep: 0.0, peak: 0.5, ..k.recipe() }, 48000).0;
            let (a, b, c) = (pitch_at(&x, 0.18), pitch_at(&x, 0.5), pitch_at(&x, 0.88));
            assert!(b > a * 2.0 && c < b * 0.5, "{k:?}: {a:.0}, {b:.0}, {c:.0} Hz");
        }
    }

    #[test]
    fn struck_sounds_have_died_away_when_they_end() {
        for k in [Sound::Impact, Sound::Boom, Sound::Slam, Sound::Chime, Sound::Success, Sound::Zap] {
            let x = make(&Recipe { space: 0.0, ..k.recipe() }, 48000).0;
            let level = |r: std::ops::Range<usize>| (x[r.clone()].iter().map(|v| v * v).sum::<f32>() / r.len() as f32).sqrt();
            let n = x.len();
            let (end, start) = (level(n * 95 / 100..n), level(0..n / 4));
            assert!(db(end / start) < -35.0, "{k:?}: still at {:.0} dB", db(end / start));
        }
    }

    #[test]
    fn the_controls_do_what_they_say() {
        let f = |r: Recipe| features(&make(&r, 48000).0, 48000.0);
        let w = Recipe { space: 0.0, ..Sound::Whoosh.recipe() };
        assert!(f(Recipe { bright: 0.9, ..w }).bright > f(Recipe { bright: 0.1, ..w }).bright * 1.5);
        assert!(f(Recipe { pitch: 0.9, ..w }).bright > f(Recipe { pitch: 0.1, ..w }).bright * 1.5);
        assert!(f(Recipe { peak: 0.8, ..w }).peak_at > 0.55 && f(Recipe { peak: 0.2, ..w }).peak_at < 0.45);
        assert!(f(Recipe { secs: 2.0, ..w }).secs == 2.0);
    }
}
