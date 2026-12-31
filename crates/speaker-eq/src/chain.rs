//! What happens to the sound on its way to a speaker.

use crate::model::{Band, MOST, RATE, Shape, Speaker};
use foley_dsp::{
    BLOCK, Fx, Line, Smooth,
    filter::{Coef, Kind, Pole, Svf, pole_k},
    gain, smooth_k, spec,
};

/// The points of the user, and two for low volume.
const ALL: usize = MOST + 2;

/// Settings in a form that can be handed to the sound thread.
#[derive(Copy, Clone, Debug)]
pub struct Plan {
    pub on: bool,
    bands: [Option<Band>; ALL],
    gain: f32,
    sides: [f32; 2],
    mono: bool,
    night: bool,
    deep: f32,
    width: f32,
    blend: f32,
    plain: bool,
    same: bool,
}

impl Plan {
    /// `volume` is that of the speaker, in decibels.
    pub fn new(s: &Speaker, volume: f32) -> Self {
        let s = &s.sane();
        let volume = if volume.is_finite() { volume } else { 0.0 };
        let mut bands = [None; ALL];
        for (to, from) in bands.iter_mut().zip(&s.bands) {
            *to = Some(*from).filter(|b| b.on);
        }
        for (to, from) in bands[MOST..].iter_mut().zip(s.quiet(volume)) {
            *to = Some(from).filter(|b| b.on);
        }
        let b = s.balance.clamp(-1.0, 1.0);
        Plan {
            on: s.on && !s.skip,
            bands,
            gain: gain(s.level - s.headroom(volume)),
            sides: [1.0 - b.max(0.0), 1.0 + b.min(0.0)],
            mono: s.mono,
            night: s.night,
            deep: s.deep.clamp(0.0, 1.0),
            width: s.width.clamp(0.0, 2.0),
            blend: s.blend.clamp(0.0, 1.0),
            plain: s.plain,
            same: s.same,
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

/// Makes the second and third harmonic of lows. Ears hear the low tone they
/// belong to, even when the speaker cannot play it.
struct Deep {
    low: Coef,
    keep: [Coef; 2],
    past: [[Svf; 2]; 2],
    level: f32,
    fall: f32,
}

impl Deep {
    fn new() -> Self {
        Deep {
            low: Coef::new(Kind::LowPass, 110.0, 0.707, 0.0, RATE),
            keep: [Coef::new(Kind::HighPass, 95.0, 0.707, 0.0, RATE), Coef::new(Kind::LowPass, 420.0, 0.707, 0.0, RATE)],
            past: [[Svf::default(); 2]; 2],
            level: 0.0,
            fall: smooth_k(60.0, RATE),
        }
    }
    fn next(&mut self, x: f32) -> f32 {
        let a = self.past[0][0].next(&self.low, x);
        let low = self.past[0][1].next(&self.low, a);
        let size = low.abs();
        self.level = if size > self.level { size } else { self.level + (size - self.level) * self.fall };
        // These two curves turn a tone into exactly its second and third
        // harmonic. Following the level keeps that true for quiet sound.
        let u = low / self.level.max(1e-5);
        let h = self.level * (0.8 * (2.0 * u * u - 1.0) + 0.5 * (4.0 * u * u * u - 3.0 * u));
        let b = self.past[1][0].next(&self.keep[0], h);
        self.past[1][1].next(&self.keep[1], b)
    }
}

/// How loud something is to ears, over the last seconds: lows count less and
/// highs a bit more, as in measurements of loudness for television.
struct Loud {
    weight: [Coef; 2],
    past: [[Svf; 2]; 2],
    power: f32,
}

impl Loud {
    fn new() -> Self {
        Loud {
            weight: [Coef::new(Kind::HighPass, 38.0, 0.5, 0.0, RATE), Coef::new(Kind::HighShelf, 1680.0, 0.707, 4.0, RATE)],
            past: Default::default(),
            power: 0.0,
        }
    }
    fn hear(&mut self, l: f32, r: f32) -> f32 {
        let mut sum = 0.0;
        for (x, past) in [l, r].into_iter().zip(&mut self.past) {
            let a = past[0].next(&self.weight[0], x);
            let b = past[1].next(&self.weight[1], a);
            sum += b * b;
        }
        sum
    }
}

/// Brings everything to one loudness, slowly enough that music keeps its own
/// ups and downs.
struct Same {
    ear: Loud,
    /// Power over some seconds, and over the last moment.
    long: f32,
    short: f32,
    heard: f32,
    /// How long it has been quiet, but not silent.
    low: f32,
    /// In decibels.
    gain: f32,
}

/// The loudness everything gets, in LUFS. Low enough that quiet things can be
/// turned up without their peaks being cut.
pub const SAME: f32 = -20.0;

impl Same {
    fn new() -> Self {
        Same { ear: Loud::new(), long: 0.0, short: 0.0, heard: 0.0, low: 0.0, gain: 0.0 }
    }
    fn lufs(power: f32) -> f32 {
        -0.691 + 10.0 * power.max(1e-12).log10()
    }
    /// Listens to a block, and says how many decibels to change it by.
    fn hear(&mut self, l: &[f32], r: &[f32]) -> f32 {
        let n = l.len() as f32;
        let power = l.iter().zip(r).map(|(l, r)| self.ear.hear(*l, *r)).sum::<f32>() / n;
        self.short += (power - self.short) * (n / (0.4 * RATE)).min(1.0);
        // Pauses must not count, or whatever follows would be far too loud.
        let now = Self::lufs(self.short);
        let quieter = now > -55.0 && now < Self::lufs(self.long) - 10.0;
        // Single louder moments do not change that.
        self.low = if quieter { self.low + n } else { (self.low - 2.0 * n).max(0.0) };
        if self.low > 3.5 * RATE {
            // Too long for a pause: something quieter has begun.
            (self.long, self.heard, self.low) = (self.short, 2.0 * RATE, 0.0);
        }
        if now > -55.0 && now > Self::lufs(self.long) - 15.0 {
            self.heard = (self.heard + n).min(5.0 * RATE);
            self.long += (power - self.long) * (n / self.heard);
            let want = (SAME - Self::lufs(self.long)).clamp(-18.0, 10.0);
            let time = n / RATE;
            // At the start it may move faster, because there is nothing to spoil.
            let fresh = if self.heard < 2.0 * RATE { 8.0 } else { 1.0 };
            // The further off, the faster. Small differences are music.
            let up = 1.2 + 0.3 * (want - self.gain - 3.0).max(0.0);
            self.gain += (want - self.gain).clamp(-3.0 * fresh * time, up * fresh * time);
            // Something much louder has begun: does not wait for the average.
            let over = now + self.gain - (SAME + 5.0);
            if over > 0.0 {
                self.gain -= over.min(25.0 * time);
                self.long = self.long.max(self.short * 0.5);
            }
        }
        self.gain
    }
}

/// Samples a sound needs around the head.
const HEAD: usize = 14;

pub struct Chain {
    k: f32,
    deep: Deep,
    deep_amount: Smooth,
    width: Smooth,
    blend: Smooth,
    /// The lows of the difference between the sides, and their past.
    near: Pole,
    far: [f32; HEAD],
    far_at: usize,
    points: [Point; ALL],
    gain: Smooth,
    sides: [Smooth; 2],
    mono: Smooth,
    night: Smooth,
    comp: Box<dyn Fx>,
    limiter: Box<dyn Fx>,
    /// How much of all this is heard. Without it, sound passes untouched.
    on: Smooth,
    dry: [Line; 2],
    /// Loudness without and with the equaliser, for a fair comparison.
    loud: [Loud; 2],
    /// How many samples were heard for it, up to its full memory.
    heard: f32,
    plain: Smooth,
    even: Smooth,
    same: Same,
    same_gain: Smooth,
    same_on: bool,
    /// The same limiter for the plain sound, in case it has to get louder.
    fair: Box<dyn Fx>,
}

/// Seconds over which loudness is compared.
const MEMORY: f32 = 4.0;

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
            deep: Deep::new(),
            deep_amount: Smooth::new(0.0),
            width: Smooth::new(1.0),
            blend: Smooth::new(0.0),
            near: Pole::default(),
            far: [0.0; HEAD],
            far_at: 0,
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
            loud: [Loud::new(), Loud::new()],
            heard: 0.0,
            plain: Smooth::new(0.0),
            even: Smooth::new(1.0),
            same: Same::new(),
            same_gain: Smooth::new(1.0),
            same_on: false,
            fair: effect("limiter", &[("ceiling", -0.5), ("release", 120.0)]),
        };
        c.set(p);
        // At the start there is nothing to glide from.
        c.points.iter_mut().for_each(|p| p.amount.jump());
        [&mut c.gain, &mut c.mono, &mut c.night, &mut c.on, &mut c.deep_amount, &mut c.width, &mut c.blend]
            .into_iter()
            .chain(&mut c.sides)
            .for_each(|s| s.jump());
        c
    }

    pub fn set(&mut self, p: &Plan) {
        self.points.iter_mut().zip(p.bands).for_each(|(p, b)| p.set(b));
        self.gain.set(p.gain);
        self.sides.iter_mut().zip(p.sides).for_each(|(s, v)| s.set(v));
        self.mono.set(p.mono as u8 as f32);
        self.night.set(p.night as u8 as f32);
        self.deep_amount.set(p.deep);
        self.width.set(p.width);
        self.blend.set(p.blend);
        self.on.set(p.on as u8 as f32);
        self.plain.set(p.plain as u8 as f32);
        if p.same && !self.same_on {
            // Begins from where things are, not from what was long ago.
            self.same = Same::new();
        }
        self.same_on = p.same;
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
        for (l, r) in l.chunks_mut(BLOCK).zip(r.chunks_mut(BLOCK)) {
            self.block(l, r);
            // The last resort. It should never be needed, but behind this come
            // speakers and ears.
            if l.iter().chain(&*r).any(|v| !v.is_finite()) {
                l.fill(0.0);
                r.fill(0.0);
                self.forget();
            }
        }
    }

    /// Clears everything that remembers past sound.
    fn forget(&mut self) {
        self.points.iter_mut().for_each(|p| p.past = [Svf::default(); 2]);
        [&mut self.comp, &mut self.limiter, &mut self.fair].into_iter().for_each(|f| f.reset());
        self.dry.iter_mut().for_each(|d| d.clear());
        self.deep = Deep::new();
        self.near = Pole::default();
        self.far = [0.0; HEAD];
        self.same = Same::new();
        self.loud = [Loud::new(), Loud::new()];
        self.heard = 0.0;
    }

    /// Keeps an ear on how loud both versions are, and puts the plain one in
    /// place of the other when asked to, at the same loudness.
    fn compare(&mut self, l: &mut [f32], r: &mut [f32], late: usize) {
        let mut sums = [0.0; 2];
        for i in 0..l.len() {
            sums[0] += self.loud[0].hear(self.dry[0].get(late - i), self.dry[1].get(late - i));
            sums[1] += self.loud[1].hear(l[i], r[i]);
        }
        let n = l.len() as f32;
        // Silence says nothing about loudness.
        if sums[0] / n > 1e-9 {
            // A short time after the start, a short time has to do.
            self.heard = (self.heard + n).min(MEMORY * RATE);
            let k = n / self.heard;
            self.loud.iter_mut().zip(sums).for_each(|(x, s)| x.power += (s / n - x.power) * k);
        }
        if self.plain.target() == 0.0 && self.plain.value() < 1e-4 {
            return;
        }
        let even = (self.loud[1].power / self.loud[0].power.max(1e-12)).sqrt().clamp(0.02, 4.0);
        self.even.set(even);
        if self.plain.value() < 1e-4 {
            self.even.jump();
        }
        // From before the delay, because this limiter adds the same again.
        let (n, mut a, mut b) = (l.len(), [0.0; BLOCK], [0.0; BLOCK]);
        for i in 0..n {
            let g = self.even.next(self.k);
            (a[i], b[i]) = (self.dry[0].get(n - 1 - i) * g, self.dry[1].get(n - 1 - i) * g);
        }
        self.fair.run(&mut a[..n], &mut b[..n], None);
        for i in 0..n {
            let m = self.plain.next(self.k);
            l[i] += (a[i] - l[i]) * m;
            r[i] += (b[i] - r[i]) * m;
        }
    }

    /// Width and blend. Both change only what differs between the sides, so
    /// voices in the middle stay exactly as they are.
    fn sides_apart(&mut self, l: &mut [f32], r: &mut [f32]) {
        let still = |s: &Smooth, v: f32| s.target() == v && (s.value() - v).abs() < 1e-4;
        if still(&self.width, 1.0) && still(&self.blend, 0.0) {
            return;
        }
        let low = pole_k(700.0, RATE);
        for (l, r) in l.iter_mut().zip(r) {
            let (m, s) = ((*l + *r) * 0.5, (*l - *r) * 0.5);
            let s = s * self.width.next(self.k);
            // The other ear gets the lows too, a moment later.
            let near = self.near.low(s, low);
            let far = std::mem::replace(&mut self.far[self.far_at], near);
            self.far_at = (self.far_at + 1) % HEAD;
            let s = s - (near + far) * 0.32 * self.blend.next(self.k);
            (*l, *r) = (m + s, m - s);
        }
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
        if self.deep_amount.target() > 0.0 || self.deep_amount.value() > 1e-4 {
            for i in 0..n {
                let h = self.deep.next((l[i] + r[i]) * 0.5) * self.deep_amount.next(k);
                l[i] += h;
                r[i] += h;
            }
        }
        self.sides_apart(l, r);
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
        if self.same_on || (self.same_gain.value() - 1.0).abs() > 1e-4 {
            let to = if self.same_on { gain(self.same.hear(l, r)) } else { 1.0 };
            self.same_gain.set(to);
            for i in 0..n {
                let g = self.same_gain.next(k);
                l[i] *= g;
                r[i] *= g;
            }
        }
        for i in 0..n {
            l[i] *= self.sides[0].next(k);
            r[i] *= self.sides[1].next(k);
        }
        self.limiter.run(l, r, None);
        let late = self.limiter.latency() + n - 1;
        self.compare(l, r, late);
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
                let mut c = Chain::new(&Plan::new(&s, 0.0));
                let x: Vec<f32> = (0..48_000).map(|i| (i as f32 * hz / RATE * std::f32::consts::TAU).sin() * 0.1).collect();
                let (mut l, mut r) = (x.clone(), x.clone());
                c.run(&mut l, &mut r);
                let got = db(rms(&l[24_000..]) / rms(&x[24_000..]));
                let want = curve(&s.bands, hz) - s.headroom(0.0);
                assert!((got - want).abs() < 0.1, "{name} at {hz} Hz: {got} instead of {want}");
            }
        }
    }

    #[test]
    fn switched_off_nothing_changes_but_the_time() {
        let mut s = on(sliders(READY[1].2));
        s.on = false;
        let mut c = Chain::new(&Plan::new(&s, 0.0));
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
        let mut c = Chain::new(&Plan::new(&s, 0.0));
        let (mut l, mut r) = (noise(96_000, 1.0), noise(96_000, 0.9));
        c.run(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.abs() <= 1.0));
        assert!(c.reduction() > 3.0);
    }

    #[test]
    fn changes_do_not_click_and_do_not_allocate() {
        let plans: Vec<Plan> = READY
            .iter()
            .map(|p| Plan::new(&on(sliders(p.2)), 0.0))
            .chain([
                Plan::new(&on(vec![Band::new(Shape::LowCut, 200.0, 0.0, 0.7), Band::new(Shape::HighShelf, 3000.0, -9.0, 0.7)]), 0.0),
                Plan::new(&Speaker { night: true, mono: true, balance: 0.7, ..on(sliders([3.0; 10])) }, 0.0),
                Plan::new(&Speaker { deep: 0.4, width: 1.5, blend: 0.8, loudness: 1.0, ..on(vec![]) }, -25.0),
                Plan::new(&Speaker::default(), 0.0),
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

    /// Whatever is in the settings, even from a damaged file, must never reach
    /// a speaker as noise, silence for good, or more than full level.
    #[test]
    fn no_settings_can_do_harm() {
        let mut rng = foley_dsp::Rng::new(77);
        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0, 1e-30, 1e30, -1e30, 24_000.0, 1e9];
        let mut any = |low: f32, high: f32, wild: bool| {
            let v = rng.both() * 0.5 + 0.5;
            if wild && rng.both() > 0.6 { odd[((rng.both() * 0.5 + 0.5) * 9.99) as usize % 10] } else { low + (high - low) * v }
        };
        for round in 0..300 {
            let wild = round % 2 == 1;
            let bands = (0..(any(0.0, 24.0, false) as usize))
                .map(|_| Band {
                    on: any(0.0, 1.0, false) > 0.1,
                    shape: Shape::ALL[any(0.0, 5.99, false) as usize].0,
                    hz: any(20.0, 20_000.0, wild),
                    db: any(-18.0, 18.0, wild),
                    q: any(0.2, 12.0, wild),
                })
                .collect();
            let s = Speaker {
                on: true,
                bands,
                level: any(-18.0, 12.0, wild),
                room: any(0.0, 1.0, false) > 0.5,
                balance: any(-1.0, 1.0, wild),
                mono: any(0.0, 1.0, false) > 0.8,
                night: any(0.0, 1.0, false) > 0.7,
                same: any(0.0, 1.0, false) > 0.7,
                loudness: any(0.0, 1.0, wild),
                deep: any(0.0, 1.0, wild),
                width: any(0.0, 2.0, wild),
                blend: any(0.0, 1.0, wild),
                plain: any(0.0, 1.0, false) > 0.8,
                ..Speaker::default()
            };
            let volume = any(-60.0, 6.0, wild);
            let mut c = Chain::new(&Plan::new(&s, volume));
            let (mut l, mut r) = (noise(4096, 1.0), noise(4096, 0.7));
            c.run(&mut l, &mut r);
            let bad = l.iter().chain(&r).find(|v| !v.is_finite() || v.abs() > 1.0);
            assert!(bad.is_none(), "round {round}: {bad:?} from {s:?} at {volume}");
            // Back to normal settings, it has to work as if nothing had been.
            c.set(&Plan::new(&on(vec![]), 0.0));
            let (mut l, mut r) = (noise(48_000, 0.1), noise(48_000, 0.1));
            c.run(&mut l, &mut r);
            let level = db(rms(&l[40_000..]) / rms(&noise(48_000, 0.1)[40_000..]));
            assert!(level.abs() < 0.5, "round {round}: {level} dB off after {s:?} at {volume}");
        }
    }

    /// The safety net itself, which no settings should ever reach.
    #[test]
    fn a_broken_filter_is_cleared_without_a_sound() {
        let mut c = Chain::new(&Plan::new(&on(sliders(READY[1].2)), 0.0));
        let (mut l, mut r) = (noise(4096, 0.2), noise(4096, 0.2));
        assert_no_alloc::assert_no_alloc(|| c.run(&mut l, &mut r));
        c.points[3].past[0].break_it();
        let (mut l, mut r) = (noise(48_000, 0.2), noise(48_000, 0.2));
        assert_no_alloc::assert_no_alloc(|| c.run(&mut l, &mut r));
        assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(rms(&l[24_000..]) > 0.02, "it does not play again");
    }

    #[test]
    fn everything_comes_out_equally_loud() {
        // Loud music, a quiet film, a pause, and a call. Fifteen seconds each.
        let part = 15 * 48_000;
        let mut x = vec![];
        for size in [0.35, 0.02, 0.0, 0.08] {
            x.extend(noise(part, size));
        }
        let mut c = Chain::new(&Plan::new(&Speaker { same: true, ..on(vec![]) }, 0.0));
        let (mut l, mut r) = (x.clone(), x.clone());
        assert_no_alloc::assert_no_alloc(|| c.run(&mut l, &mut r));
        let lufs = |y: &[f32]| {
            let mut m = Loud::new();
            Same::lufs(y.iter().map(|v| m.hear(*v, *v)).sum::<f32>() / y.len() as f32)
        };
        let before: Vec<f32> = [0, 1, 3].iter().map(|i| lufs(&x[i * part + 11 * 48_000..(i + 1) * part])).collect();
        let after: Vec<f32> = [0, 1, 3].iter().map(|i| lufs(&l[i * part + 11 * 48_000..(i + 1) * part])).collect();
        assert!(before[0] - before[1] > 20.0, "{before:?}");
        // The quiet one can be turned up by 10 dB at most.
        assert!((after[0] - SAME).abs() < 1.0 && (after[2] - SAME).abs() < 1.0, "{after:?}");
        assert!((after[1] - (before[1] + 10.0)).abs() < 1.0, "{before:?} {after:?}");
        assert!(l[2 * part + 48_000..3 * part].iter().all(|v| *v == 0.0));
        // After the film, something loud is caught within a second.
        let mut c = Chain::new(&Plan::new(&Speaker { same: true, ..on(vec![]) }, 0.0));
        let mut y = noise(part, 0.02);
        y.extend(noise(3 * 48_000, 0.35));
        let mut z = y.clone();
        c.run(&mut y, &mut z);
        let second = lufs(&y[part + 48_000..part + 96_000]);
        assert!(second < SAME + 6.0, "still {second} LUFS after a second");
    }

    #[test]
    fn the_comparison_is_equally_loud() {
        for (name, bands, room) in
            [("bass", sliders(READY[1].2), true), ("voices", sliders(READY[3].2), true), ("no room", sliders([4.0; 10]), false)]
        {
            let s = Speaker { room, ..on(bands) };
            let mut c = Chain::new(&Plan::new(&s, 0.0));
            // Pink, as music is, more or less.
            let mut p = Pole::default();
            let k = pole_k(300.0, RATE);
            let x: Vec<f32> = noise(480_000, 0.35).iter().map(|v| p.low(*v, k) * 2.0 + v * 0.12).collect();
            let (mut l, mut r) = (x.clone(), x.clone());
            c.run(&mut l[..288_000], &mut r[..288_000]);
            c.set(&Plan::new(&Speaker { plain: true, ..s.clone() }, 0.0));
            c.run(&mut l[288_000..], &mut r[288_000..]);
            let loudness = |y: &[f32]| {
                let mut m = Loud::new();
                10.0 * (y.iter().map(|v| m.hear(*v, *v)).sum::<f32>() / y.len() as f32).log10()
            };
            let (with, without) = (loudness(&l[96_000..280_000]), loudness(&l[300_000..]));
            assert!((with - without).abs() < 0.3, "{name}: {with} with and {without} without");
            // And it is the plain sound, only louder or quieter.
            let d = c.latency();
            let g = l[400_000] / x[400_000 - d];
            assert!(!room || (400_000..401_000).all(|i| (l[i] - x[i - d] * g).abs() < 2e-3), "{name}");
            assert!(l.iter().all(|v| v.abs() <= 1.0));
        }
    }

    #[test]
    fn small_speakers_get_harmonics_and_only_of_lows() {
        let level = |x: &[f32], hz: f32| {
            let (mut a, mut b) = (0.0f64, 0.0f64);
            for (i, v) in x.iter().enumerate() {
                let w = (i as f64 * hz as f64 / RATE as f64) * std::f64::consts::TAU;
                (a, b) = (a + *v as f64 * w.cos(), b + *v as f64 * w.sin());
            }
            (2.0 * (a * a + b * b).sqrt() / x.len() as f64) as f32
        };
        let play = |hz: f32, size: f32| {
            let mut c = Chain::new(&Plan::new(&Speaker { deep: 1.0, ..on(vec![]) }, 0.0));
            let mut l: Vec<f32> = (0..96_000).map(|i| (i as f32 * hz / RATE * std::f32::consts::TAU).sin() * size).collect();
            let mut r = l.clone();
            c.run(&mut l, &mut r);
            l.split_off(48_000)
        };
        let x = play(60.0, 0.2);
        let (one, two, three) = (level(&x, 60.0), level(&x, 120.0), level(&x, 180.0));
        assert!((one - 0.2).abs() < 0.02 && two > 0.05 && three > 0.03, "{one} {two} {three}");
        // The same picture ten times quieter.
        let y = play(60.0, 0.02);
        assert!((level(&y, 120.0) * 10.0 / two - 1.0).abs() < 0.1);
        let z = play(1000.0, 0.2);
        assert!(level(&z, 2000.0) < 0.0005 && x.iter().sum::<f32>().abs() / 48_000.0 < 0.001);
    }

    #[test]
    fn width_and_blend_leave_the_middle_alone() {
        let s = Speaker { width: 1.6, blend: 1.0, ..on(vec![]) };
        let plain = |x: &[f32], y: &[f32], s: &Speaker| {
            let mut c = Chain::new(&Plan::new(s, 0.0));
            let (mut l, mut r) = (x.to_vec(), y.to_vec());
            c.run(&mut l, &mut r);
            (l, r)
        };
        let x = noise(48_000, 0.2);
        let (a, _) = plain(&x, &x, &s);
        let (b, _) = plain(&x, &x, &on(vec![]));
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6));
        // A sound on the left only: the right ear gets the lows of it.
        let zero = vec![0.0; 48_000];
        let tone = |hz: f32| (0..48_000).map(|i| (i as f32 * hz / RATE * std::f32::consts::TAU).sin() * 0.2).collect::<Vec<f32>>();
        let blend = Speaker { blend: 1.0, ..on(vec![]) };
        let across = |hz: f32| {
            let (l, r) = plain(&tone(hz), &zero, &blend);
            db(rms(&r[24_000..]) / rms(&l[24_000..]))
        };
        let (low, high) = (across(100.0), across(6000.0));
        assert!((-9.0..-4.0).contains(&low) && high < -20.0, "{low} dB in the lows, {high} dB in the highs");
        // No width at all is mono.
        let (l, r) = plain(&x, &zero, &Speaker { width: 0.0, ..on(vec![]) });
        assert!(l.iter().zip(&r).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn a_broken_sample_does_no_lasting_harm() {
        let mut c = Chain::new(&Plan::new(&on(sliders(READY[1].2)), 0.0));
        let (mut l, mut r) = (vec![f32::NAN; 64], vec![f32::INFINITY; 64]);
        c.run(&mut l, &mut r);
        let (mut l, mut r) = (noise(48_000, 0.1), noise(48_000, 0.1));
        c.run(&mut l, &mut r);
        assert!(l.iter().chain(&r).all(|v| v.is_finite()) && rms(&l) > 0.01);
    }
}
