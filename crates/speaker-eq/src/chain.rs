//! What happens to the sound on its way to a speaker.

use crate::model::{Band, MOST, RATE, Shape, Speaker};
use foley_dsp::{
    BLOCK, Fx, Line, Smooth,
    filter::{Coef, Kind, Svf},
    gain, smooth_k, spec,
};

/// Settings in a form that can be handed to the sound thread.
#[derive(Copy, Clone, Debug)]
pub struct Plan {
    pub on: bool,
    bands: [Option<Band>; MOST],
    gain: f32,
    sides: [f32; 2],
    mono: bool,
    night: bool,
}

impl Plan {
    pub fn new(s: &Speaker) -> Self {
        let mut bands = [None; MOST];
        for (to, from) in bands.iter_mut().zip(&s.bands) {
            *to = Some(*from).filter(|b| b.on);
        }
        let b = s.balance.clamp(-1.0, 1.0);
        Plan {
            on: s.on,
            bands,
            gain: gain(s.level - s.headroom()),
            sides: [1.0 - b.max(0.0), 1.0 + b.min(0.0)],
            mono: s.mono,
            night: s.night,
        }
    }
}

/// A band that glides to new settings.
struct Point {
    shape: Option<Shape>,
    want: Option<Band>,
    /// The frequency in octaves, so that moves feel even.
    hz: Smooth,
    db: Smooth,
    q: Smooth,
    /// How much of the band is heard.
    amount: Smooth,
    coef: Coef,
    past: [Svf; 2],
}

/// Coefficients are made anew this often while something moves.
const STEP: usize = 16;

impl Point {
    fn set(&mut self, b: Option<Band>) {
        self.want = b;
        let Some(b) = b else { return self.amount.set(0.0) };
        if self.shape == Some(b.shape) {
            self.aim(&b);
        } else if self.amount.value() < 1e-3 {
            self.begin(&b);
        } else {
            // Another shape: fades out first, then in with the new one.
            self.amount.set(0.0);
        }
    }
    fn aim(&mut self, b: &Band) {
        self.hz.set(b.hz.log2());
        self.db.set(b.db);
        self.q.set(b.q);
        self.amount.set(1.0);
    }
    fn begin(&mut self, b: &Band) {
        self.shape = Some(b.shape);
        self.aim(b);
        [&mut self.hz, &mut self.db, &mut self.q].into_iter().for_each(|s| s.jump());
        self.past = [Svf::default(); 2];
        self.make();
    }
    fn make(&mut self) {
        let kind = self.shape.map_or(Kind::Off, |s| s.kind());
        self.coef = Coef::new(kind, self.hz.value().exp2(), self.q.value(), self.db.value(), RATE);
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], k: f32) {
        if self.amount.value() < 1e-3 && self.amount.target() == 0.0 {
            match self.want {
                Some(b) if self.shape != Some(b.shape) => self.begin(&b),
                Some(b) => self.aim(&b),
                None => return self.shape = None,
            }
        }
        for (l, r) in l.chunks_mut(STEP).zip(r.chunks_mut(STEP)) {
            let moving = [&self.hz, &self.db, &self.q].iter().any(|s| s.value() != s.target());
            if moving {
                [&mut self.hz, &mut self.db, &mut self.q].into_iter().for_each(|s| {
                    s.skip(l.len(), k);
                });
                self.make();
            }
            let from = self.amount.value();
            let to = self.amount.skip(l.len(), k);
            let step = (to - from) / l.len() as f32;
            for i in 0..l.len() {
                let a = from + step * (i + 1) as f32;
                let (x, y) = (self.past[0].next(&self.coef, l[i]), self.past[1].next(&self.coef, r[i]));
                l[i] += (x - l[i]) * a;
                r[i] += (y - r[i]) * a;
            }
        }
    }
}

pub struct Chain {
    k: f32,
    points: [Point; MOST],
    gain: Smooth,
    sides: [Smooth; 2],
    mono: Smooth,
    night: Smooth,
    comp: Box<dyn Fx>,
    limiter: Box<dyn Fx>,
    /// How much of all this is heard. Without it, sound passes untouched.
    on: Smooth,
    dry: [Line; 2],
}

fn effect(kind: &str, set: &[(&str, f32)]) -> Box<dyn Fx> {
    let s = spec(kind).unwrap_or_else(|| unreachable!("{kind} is built in"));
    let mut fx = s.make(RATE);
    for (id, v) in set {
        fx.set(s.index(id).unwrap_or_else(|| unreachable!("{kind} has {id}")), *v);
    }
    fx.reset();
    fx
}

impl Chain {
    pub fn new(p: &Plan) -> Self {
        let mut c = Chain {
            k: smooth_k(20.0, RATE),
            points: std::array::from_fn(|_| Point {
                shape: None,
                want: None,
                hz: Smooth::new(10.0),
                db: Smooth::new(0.0),
                q: Smooth::new(1.0),
                amount: Smooth::new(0.0),
                coef: Coef::new(Kind::Off, 1000.0, 1.0, 0.0, RATE),
                past: [Svf::default(); 2],
            }),
            gain: Smooth::new(1.0),
            sides: [Smooth::new(1.0); 2],
            mono: Smooth::new(0.0),
            night: Smooth::new(0.0),
            comp: effect(
                "compressor",
                &[("threshold", -34.0), ("ratio", 3.0), ("knee", 12.0), ("attack", 15.0), ("release", 350.0), ("makeup", 9.0)],
            ),
            limiter: effect("limiter", &[("ceiling", -0.5), ("release", 120.0)]),
            on: Smooth::new(0.0),
            dry: [Line::new(4096), Line::new(4096)],
        };
        c.set(p);
        // At the start there is nothing to glide from.
        c.points.iter_mut().for_each(|p| p.amount.jump());
        [&mut c.gain, &mut c.mono, &mut c.night, &mut c.on].into_iter().chain(&mut c.sides).for_each(|s| s.jump());
        c
    }

    pub fn set(&mut self, p: &Plan) {
        self.points.iter_mut().zip(p.bands).for_each(|(p, b)| p.set(b));
        self.gain.set(p.gain);
        self.sides.iter_mut().zip(p.sides).for_each(|(s, v)| s.set(v));
        self.mono.set(p.mono as u8 as f32);
        self.night.set(p.night as u8 as f32);
        self.on.set(p.on as u8 as f32);
    }

    /// Samples of delay. The same whether it is on or off.
    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }
    /// How far the limiter turns down, in decibels.
    pub fn reduction(&self) -> f32 {
        if self.on.target() > 0.0 { self.limiter.reduction() } else { 0.0 }
    }

    pub fn run(&mut self, l: &mut [f32], r: &mut [f32]) {
        l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)).for_each(|(l, r)| self.block(l, r));
    }

    fn block(&mut self, l: &mut [f32], r: &mut [f32]) {
        let (n, k) = (l.len(), self.k);
        for i in 0..n {
            // One broken sample must not silence the filters for good.
            for x in [&mut l[i], &mut r[i]] {
                if !x.is_finite() {
                    *x = 0.0;
                }
            }
            self.dry[0].push(l[i]);
            self.dry[1].push(r[i]);
        }
        for i in 0..n {
            let (g, m) = (self.gain.next(k), self.mono.next(k) * 0.5);
            let (a, b) = (l[i] * g, r[i] * g);
            l[i] = a + (b - a) * m;
            r[i] = b + (a - b) * m;
        }
        self.points.iter_mut().for_each(|p| p.run(l, r, k));
        if self.night.target() > 0.0 || self.night.value() > 1e-3 {
            let (mut a, mut b) = ([0.0; BLOCK], [0.0; BLOCK]);
            a[..n].copy_from_slice(l);
            b[..n].copy_from_slice(r);
            self.comp.run(&mut a[..n], &mut b[..n], None);
            for i in 0..n {
                let m = self.night.next(k);
                l[i] += (a[i] - l[i]) * m;
                r[i] += (b[i] - r[i]) * m;
            }
        }
        for i in 0..n {
            l[i] *= self.sides[0].next(k);
            r[i] *= self.sides[1].next(k);
        }
        self.limiter.run(l, r, None);
        let late = self.limiter.latency() + n - 1;
        if self.on.value() == 1.0 && self.on.target() == 1.0 {
            return;
        }
        for i in 0..n {
            let mut m = self.on.next(k);
            if (m - self.on.target()).abs() < 1e-4 {
                self.on.jump();
                m = self.on.target();
            }
            let (a, b) = (self.dry[0].get(late - i), self.dry[1].get(late - i));
            // Written so that nothing at all remains of it when it is off.
            l[i] = a * (1.0 - m) + l[i] * m;
            r[i] = b * (1.0 - m) + r[i] * m;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{READY, curve, sliders};
    use foley_dsp::db;

    #[global_allocator]
    static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

    fn noise(n: usize, level: f32) -> Vec<f32> {
        let mut s = 1u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
            })
            .collect()
    }
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }
    fn on(bands: Vec<Band>) -> Speaker {
        Speaker { on: true, bands, ..Speaker::default() }
    }

    #[test]
    fn a_tone_comes_out_as_the_curve_says() {
        for (name, _, g) in READY {
            let s = on(sliders(g));
            for hz in [40.0, 100.0, 330.0, 1000.0, 3000.0, 9000.0] {
                let mut c = Chain::new(&Plan::new(&s));
                let x: Vec<f32> = (0..48_000).map(|i| (i as f32 * hz / RATE * std::f32::consts::TAU).sin() * 0.1).collect();
                let (mut l, mut r) = (x.clone(), x.clone());
                c.run(&mut l, &mut r);
                let got = db(rms(&l[24_000..]) / rms(&x[24_000..]));
                let want = curve(&s.bands, hz) - s.headroom();
                assert!((got - want).abs() < 0.1, "{name} at {hz} Hz: {got} instead of {want}");
            }
        }
    }

    #[test]
    fn switched_off_nothing_changes_but_the_time() {
        let mut s = on(sliders(READY[1].2));
        s.on = false;
        let mut c = Chain::new(&Plan::new(&s));
        let x = noise(20_000, 1.0);
        let (mut l, mut r) = (x.clone(), x.clone());
        c.run(&mut l, &mut r);
        let d = c.latency();
        assert!(d < 480, "{d} samples is too late");
        assert!((d..x.len()).all(|i| l[i] == x[i - d] && r[i] == x[i - d]));
    }

    #[test]
    fn boosts_never_pass_full_level() {
        let mut s = on(sliders([12.0; 10]));
        (s.room, s.level) = (false, 12.0);
        let mut c = Chain::new(&Plan::new(&s));
        let (mut l, mut r) = (noise(96_000, 1.0), noise(96_000, 0.9));
        c.run(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.abs() <= 1.0));
        assert!(c.reduction() > 3.0);
    }

    #[test]
    fn changes_do_not_click_and_do_not_allocate() {
        let plans: Vec<Plan> = READY
            .iter()
            .map(|p| Plan::new(&on(sliders(p.2))))
            .chain([
                Plan::new(&on(vec![Band::new(Shape::LowCut, 200.0, 0.0, 0.7), Band::new(Shape::HighShelf, 3000.0, -9.0, 0.7)])),
                Plan::new(&Speaker { night: true, mono: true, balance: 0.7, ..on(sliders([3.0; 10])) }),
                Plan::new(&Speaker::default()),
            ])
            .collect();
        let mut c = Chain::new(&plans[0]);
        let x: Vec<f32> = (0..480_000).map(|i| (i as f32 * 100.0 / RATE * std::f32::consts::TAU).sin() * 0.25).collect();
        let (mut l, mut r) = (x.clone(), x);
        assert_no_alloc::assert_no_alloc(|| {
            for (i, (a, b)) in l.chunks_mut(256).zip(r.chunks_mut(256)).enumerate() {
                if i % 40 == 39 {
                    c.set(&plans[(i / 40) % plans.len()]);
                }
                c.run(a, b);
            }
        });
        // A 100 Hz tone at this level changes by at most 0.02 per sample, even boosted.
        let jump = l.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.03, "a jump of {jump}");
    }

    #[test]
    fn a_broken_sample_does_no_lasting_harm() {
        let mut c = Chain::new(&Plan::new(&on(sliders(READY[1].2))));
        let (mut l, mut r) = (vec![f32::NAN; 64], vec![f32::INFINITY; 64]);
        c.run(&mut l, &mut r);
        let (mut l, mut r) = (noise(48_000, 0.1), noise(48_000, 0.1));
        c.run(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.is_finite()) && rms(&l) > 0.01);
    }
}
