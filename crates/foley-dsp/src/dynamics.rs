//! Effects that act on level.

use crate::{BLOCK, Fx, Line, Side, Smooth, Spec, Unit::*, db, filter::*, gain, p, smooth_k};

/// Follows level: fast up, slow down.
#[derive(Copy, Clone, Default)]
struct Follow {
    v: f32,
}

impl Follow {
    #[inline]
    fn next(&mut self, x: f32, up: f32, down: f32) -> f32 {
        self.v += (x - self.v) * if x > self.v { up } else { down };
        self.v
    }
}

/// How many decibels to turn down, with a soft corner of width `knee`.
pub fn compress(level: f32, threshold: f32, ratio: f32, knee: f32) -> f32 {
    let over = level - threshold;
    let slope = 1.0 - 1.0 / ratio.max(1.0);
    if 2.0 * over < -knee {
        0.0
    } else if 2.0 * over.abs() <= knee && knee > 0.0 {
        slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        slope * over
    }
}

struct Compressor {
    rate: f32,
    v: [f32; 7],
    env: Follow,
    up: f32,
    down: f32,
    hp: [Svf; 2],
    c: Coef,
    makeup: Smooth,
    k: f32,
    shown: f32,
}

fn comp_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Compressor {
        rate,
        v: [0.0; 7],
        env: Follow::default(),
        up: 0.0,
        down: 0.0,
        hp: Default::default(),
        c: Coef::new(Kind::HighPass, 20.0, 0.7, 0.0, rate),
        makeup: Smooth::new(1.0),
        k: smooth_k(10.0, rate),
        shown: 0.0,
    })
}

impl Fx for Compressor {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(6)] = v;
        match i {
            3 => self.up = smooth_k(v, self.rate),
            4 => self.down = smooth_k(v, self.rate),
            5 => self.makeup.set(gain(v)),
            6 => self.c = Coef::new(Kind::HighPass, v, 0.7, 0.0, self.rate),
            _ => {}
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], side: Side) {
        let [threshold, ratio, knee, ..] = self.v;
        let mut most = 0f32;
        for i in 0..l.len() {
            let (a, b) = side.map_or((l[i], r[i]), |s| (s.0[i], s.1[i]));
            let (a, b) = (self.hp[0].next(&self.c, a), self.hp[1].next(&self.c, b));
            let want = compress(db(a.abs().max(b.abs())), threshold, ratio, knee);
            let cut = self.env.next(want, self.up, self.down);
            most = most.max(cut);
            let g = gain(-cut) * self.makeup.next(self.k);
            l[i] *= g;
            r[i] *= g;
        }
        self.shown = most;
    }
    fn reset(&mut self) {
        self.env = Follow::default();
        self.hp = Default::default();
        self.makeup.jump();
        self.shown = 0.0;
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

/// Estimates the peak between samples by looking at three points in between.
#[derive(Clone)]
pub struct TruePeak {
    hist: [f32; 12],
    taps: [[f32; 12]; 3],
}

impl Default for TruePeak {
    fn default() -> Self {
        let mut taps = [[0.0; 12]; 3];
        for (p, t) in taps.iter_mut().enumerate() {
            let frac = (p + 1) as f64 / 4.0;
            for (i, v) in t.iter_mut().enumerate() {
                // hist[5] and hist[6] surround the point.
                let x = i as f64 - 5.0 - frac;
                let s = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / 6.5).cos();
                *v = (s * w) as f32;
            }
            let sum: f32 = t.iter().sum();
            t.iter_mut().for_each(|v| *v /= sum);
        }
        TruePeak { hist: [0.0; 12], taps }
    }
}

impl TruePeak {
    /// Samples between pushing a sample and it being measured.
    pub const DELAY: usize = 6;
    #[inline]
    pub fn next(&mut self, x: f32) -> f32 {
        self.hist.copy_within(1.., 0);
        self.hist[11] = x;
        let mut m = self.hist[5].abs().max(self.hist[6].abs());
        for t in &self.taps {
            m = m.max(t.iter().zip(&self.hist).map(|(a, b)| a * b).sum::<f32>().abs());
        }
        m
    }
}

/// Never lets the level, even between samples, pass the ceiling.
struct Limiter {
    rate: f32,
    look: usize,
    drive: Smooth,
    ceiling: f32,
    release: f32,
    k: f32,
    tp: [TruePeak; 2],
    delay: [Line; 2],
    /// The lowest gain wanted within the look-ahead window.
    queue: Vec<(u64, f32)>,
    head: usize,
    len: usize,
    n: u64,
    env: f32,
    avg: Vec<f32>,
    avg_at: usize,
    sum: f64,
    shown: f32,
}

fn limiter_new(rate: f32) -> Box<dyn Fx> {
    let look = (rate * 0.002) as usize;
    Box::new(Limiter {
        rate,
        look,
        drive: Smooth::new(1.0),
        ceiling: 0.9,
        release: 0.0,
        k: smooth_k(10.0, rate),
        tp: Default::default(),
        delay: [Line::new(look + 16), Line::new(look + 16)],
        queue: vec![(0, 1.0); look + 2],
        head: 0,
        len: 0,
        n: 0,
        env: 1.0,
        avg: vec![1.0; look],
        avg_at: 0,
        sum: look as f64,
        shown: 0.0,
    })
}

impl Fx for Limiter {
    fn set(&mut self, i: usize, v: f32) {
        match i {
            0 => self.drive.set(gain(v)),
            1 => self.ceiling = gain(v),
            _ => self.release = smooth_k(v, self.rate),
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let cap = self.queue.len();
        let mut low = 1f32;
        for i in 0..l.len() {
            let d = self.drive.next(self.k);
            let (a, b) = (l[i] * d, r[i] * d);
            let peak = self.tp[0].next(a).max(self.tp[1].next(b));
            // A hair of margin covers what four points per sample can miss.
            let want = (self.ceiling * 0.985 / peak.max(1e-9)).min(1.0);
            // Sliding minimum over the window.
            while self.len > 0 && self.queue[(self.head + self.len - 1) % cap].1 >= want {
                self.len -= 1;
            }
            self.queue[(self.head + self.len) % cap] = (self.n, want);
            self.len += 1;
            while self.queue[self.head].0 + (self.look as u64) < self.n {
                self.head = (self.head + 1) % cap;
                self.len -= 1;
            }
            let min = self.queue[self.head].1;
            self.n += 1;
            self.env = min.min(self.env + (1.0 - self.env) * self.release);
            // An average of values that are all low enough is low enough too.
            self.sum += (self.env - self.avg[self.avg_at]) as f64;
            self.avg[self.avg_at] = self.env;
            self.avg_at = (self.avg_at + 1) % self.look;
            let g = ((self.sum / self.look as f64) as f32).min(1.0);
            low = low.min(g);
            self.delay[0].push(a);
            self.delay[1].push(b);
            let n = self.latency();
            l[i] = self.delay[0].get(n) * g;
            r[i] = self.delay[1].get(n) * g;
        }
        self.shown = -db(low);
    }
    fn reset(&mut self) {
        self.drive.jump();
        self.tp = Default::default();
        self.delay.iter_mut().for_each(|d| d.clear());
        (self.head, self.len, self.n, self.env, self.avg_at) = (0, 0, 0, 1.0, 0);
        self.avg.fill(1.0);
        self.sum = self.look as f64;
        self.shown = 0.0;
    }
    fn latency(&self) -> usize {
        self.look - 1 + TruePeak::DELAY
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

struct Gate {
    rate: f32,
    v: [f32; 5],
    env: Follow,
    open: bool,
    hold: usize,
    cut: f32,
    shown: f32,
}

fn gate_new(rate: f32) -> Box<dyn Fx> {
    Box::new(Gate { rate, v: [0.0; 5], env: Follow::default(), open: false, hold: 0, cut: 0.0, shown: 0.0 })
}

impl Fx for Gate {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(4)] = v;
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], side: Side) {
        let [threshold, range, attack, hold, release] = self.v;
        let (up, down) = (smooth_k(0.1, self.rate), smooth_k(10.0, self.rate));
        let (opening, closing) = (smooth_k(attack, self.rate), smooth_k(release, self.rate));
        let mut most = 0f32;
        for i in 0..l.len() {
            let (a, b) = side.map_or((l[i], r[i]), |s| (s.0[i], s.1[i]));
            let level = db(self.env.next(a.abs().max(b.abs()), up, down));
            // It closes 3 dB lower than it opens, so it does not flutter.
            if level > threshold {
                self.open = true;
                self.hold = (hold * 0.001 * self.rate) as usize;
            } else if level < threshold - 3.0 {
                if self.hold > 0 { self.hold -= 1 } else { self.open = false }
            }
            let want = if self.open { 0.0 } else { -range };
            self.cut += (want - self.cut) * if self.open { opening } else { closing };
            most = most.max(self.cut);
            let g = gain(-self.cut);
            l[i] *= g;
            r[i] *= g;
        }
        self.shown = most;
    }
    fn reset(&mut self) {
        self.env = Follow::default();
        self.open = false;
        self.cut = 0.0;
        self.hold = 0;
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

/// Compares a quick and a slow level to find attacks, whatever the loudness.
struct Transient {
    rate: f32,
    v: [Smooth; 3],
    fast: Follow,
    slow: Follow,
    long: Follow,
    k: f32,
}

fn transient_new(rate: f32) -> Box<dyn Fx> {
    let f = Follow::default();
    Box::new(Transient { rate, v: Default::default(), fast: f, slow: f, long: f, k: smooth_k(10.0, rate) })
}

impl Fx for Transient {
    fn set(&mut self, i: usize, v: f32) {
        self.v[i.min(2)].set(if i == 2 { gain(v) } else { v });
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let k = |ms| smooth_k(ms, self.rate);
        let (f_up, s_up, down, long) = (k(0.5), k(20.0), k(60.0), k(400.0));
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let x = a.abs().max(b.abs()) + 1e-6;
            let fast = self.fast.next(x, f_up, down);
            let slow = self.slow.next(x, s_up, down);
            let late = self.long.next(x, f_up, long);
            let attack = (db(fast / slow) / 12.0).clamp(0.0, 1.0);
            let sustain = (db(late / fast) / 12.0).clamp(0.0, 1.0);
            let [at, su, out] = &mut self.v;
            let g = gain(at.next(self.k) * attack + su.next(self.k) * sustain) * out.next(self.k);
            *a *= g;
            *b *= g;
        }
    }
    fn reset(&mut self) {
        self.v.iter_mut().for_each(|v| v.jump());
        (self.fast, self.slow, self.long) = Default::default();
    }
}

/// Splits sound so that the parts add up to the original level at every frequency.
#[derive(Clone)]
struct Split {
    lp: Coef,
    hp: Coef,
    s: [Svf; 4],
}

impl Split {
    fn new(hz: f32, rate: f32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        Split { lp: Coef::new(Kind::LowPass, hz, q, 0.0, rate), hp: Coef::new(Kind::HighPass, hz, q, 0.0, rate), s: Default::default() }
    }
    #[inline]
    fn next(&mut self, x: f32) -> (f32, f32) {
        let a = self.s[0].next(&self.lp, x);
        let b = self.s[2].next(&self.hp, x);
        (self.s[1].next(&self.lp, a), self.s[3].next(&self.hp, b))
    }
}

struct Multiband {
    rate: f32,
    v: [f32; 8],
    split: [[Split; 2]; 2],
    /// Gives the low band the same phase shift the upper split gave the others.
    align: [Split; 2],
    env: [Follow; 3],
    shown: f32,
}

fn multiband_new(rate: f32) -> Box<dyn Fx> {
    let (a, b) = (Split::new(200.0, rate), Split::new(3000.0, rate));
    Box::new(Multiband {
        rate,
        v: [0.0; 8],
        split: [[a.clone(), b.clone()], [a, b.clone()]],
        align: [b.clone(), b],
        env: Default::default(),
        shown: 0.0,
    })
}

impl Fx for Multiband {
    fn set(&mut self, i: usize, v: f32) {
        let i = i.min(7);
        if self.v[i] == v {
            return;
        }
        self.v[i] = v;
        if i < 2 {
            for ch in 0..2 {
                let n = Split::new(v, self.rate);
                (self.split[ch][i].lp, self.split[ch][i].hp) = (n.lp, n.hp);
                if i == 1 {
                    (self.align[ch].lp, self.align[ch].hp) = (n.lp, n.hp);
                }
            }
        }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let [_, _, t_low, t_mid, t_high, ratio, amount, out] = self.v;
        let (up, down, out) = (smooth_k(8.0, self.rate), smooth_k(120.0, self.rate), gain(out));
        let mut most = 0f32;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let mut bands = [[0.0; 2]; 3];
            for (ch, x) in [*a, *b].into_iter().enumerate() {
                let (low, rest) = self.split[ch][0].next(x);
                let (mid, high) = self.split[ch][1].next(rest);
                let (p, q) = self.align[ch].next(low);
                (bands[0][ch], bands[1][ch], bands[2][ch]) = (p + q, mid, high);
            }
            (*a, *b) = (0.0, 0.0);
            for (n, t) in [t_low, t_mid, t_high].into_iter().enumerate() {
                let want = compress(db(bands[n][0].abs().max(bands[n][1].abs())), t, ratio, 6.0) * amount;
                let cut = self.env[n].next(want, up, down);
                most = most.max(cut);
                let g = gain(-cut) * out;
                *a += bands[n][0] * g;
                *b += bands[n][1] * g;
            }
        }
        self.shown = most;
    }
    fn reset(&mut self) {
        self.env = Default::default();
        for s in self.split.iter_mut().flatten().chain(&mut self.align) {
            s.s = Default::default();
        }
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

struct DeEss {
    rate: f32,
    v: [f32; 3],
    split: [Split; 2],
    env: Follow,
    body: Follow,
    shown: f32,
}

fn deess_new(rate: f32) -> Box<dyn Fx> {
    let s = Split::new(6000.0, rate);
    Box::new(DeEss { rate, v: [6000.0, 0.0, 0.0], split: [s.clone(), s], env: Follow::default(), body: Follow::default(), shown: 0.0 })
}

impl Fx for DeEss {
    fn set(&mut self, i: usize, v: f32) {
        if i == 0 && self.v[0] != v {
            let n = Split::new(v, self.rate);
            self.split.iter_mut().for_each(|s| (s.lp, s.hp) = (n.lp, n.hp));
        }
        self.v[i.min(2)] = v;
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        let (up, down) = (smooth_k(0.8, self.rate), smooth_k(50.0, self.rate));
        let slow = smooth_k(80.0, self.rate);
        let mut most = 0f32;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let ((la, ha), (lb, hb)) = (self.split[0].next(*a), self.split[1].next(*b));
            // Judged against the rest of the voice, so it works at any level.
            let body = self.body.next(la.abs().max(lb.abs()), slow, slow) + 1e-5;
            let over = db(ha.abs().max(hb.abs()) / body) - self.v[1];
            let cut = self.env.next(over.clamp(0.0, self.v[2]), up, down);
            most = most.max(cut);
            let g = gain(-cut);
            (*a, *b) = (la + ha * g, lb + hb * g);
        }
        self.shown = most;
    }
    fn reset(&mut self) {
        (self.env, self.body) = Default::default();
        self.split.iter_mut().for_each(|s| s.s = Default::default());
    }
    fn reduction(&self) -> f32 {
        self.shown
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    const { assert!(BLOCK >= 1) };
    vec![
        Spec {
            kind: "compressor",
            name: "Compressor",
            group: "Dynamics",
            help: "Evens out level. Can listen to another track, to make music dip under a voice.",
            params: vec![
                p("threshold", "Threshold", -60.0, 0.0, -18.0, Db),
                p("ratio", "Ratio", 1.0, 20.0, 3.0, Ratio).log(),
                p("knee", "Softness", 0.0, 24.0, 6.0, Db),
                p("attack", "Attack", 0.1, 200.0, 10.0, Ms).log(),
                p("release", "Release", 5.0, 2000.0, 120.0, Ms).log(),
                p("makeup", "Make-up", -12.0, 24.0, 0.0, Db),
                p("listen", "Ignore below", 20.0, 500.0, 20.0, Hz).log(),
            ],
            presets: &[
                ("Steady voice", &[("threshold", -22.0), ("ratio", 3.5), ("attack", 6.0), ("release", 90.0), ("makeup", 4.0)]),
                ("Glue", &[("threshold", -14.0), ("ratio", 2.0), ("attack", 30.0), ("release", 200.0), ("listen", 90.0)]),
                ("Punch", &[("threshold", -20.0), ("ratio", 5.0), ("attack", 35.0), ("release", 60.0), ("makeup", 4.0)]),
                ("Duck under another track", &[("threshold", -35.0), ("ratio", 4.0), ("attack", 25.0), ("release", 450.0)]),
            ],
            side: true,
            make: crate::Make::Own(comp_new),
        },
        Spec {
            kind: "limiter",
            name: "Limiter",
            group: "Dynamics",
            help: "Turns up the level without ever passing the ceiling, even between samples.",
            params: vec![
                p("gain", "Drive", -12.0, 24.0, 0.0, Db),
                p("ceiling", "Ceiling", -12.0, 0.0, -1.0, Db),
                p("release", "Release", 5.0, 1000.0, 80.0, Ms).log(),
            ],
            presets: &[("Safety", &[("ceiling", -1.0)]), ("Louder", &[("gain", 6.0), ("ceiling", -1.0), ("release", 60.0)])],
            side: false,
            make: crate::Make::Own(limiter_new),
        },
        Spec {
            kind: "gate",
            name: "Gate",
            group: "Dynamics",
            help: "Quiets everything below a level, such as room noise between words.",
            params: vec![
                p("threshold", "Threshold", -80.0, 0.0, -45.0, Db),
                p("range", "Range", -90.0, 0.0, -30.0, Db),
                p("attack", "Attack", 0.1, 50.0, 1.0, Ms).log(),
                p("hold", "Hold", 0.0, 500.0, 40.0, Ms),
                p("release", "Release", 5.0, 1000.0, 120.0, Ms).log(),
            ],
            presets: &[
                ("Gentle for voice", &[("threshold", -48.0), ("range", -12.0), ("release", 250.0)]),
                ("Hard cut", &[("range", -90.0), ("release", 30.0)]),
            ],
            side: true,
            make: crate::Make::Own(gate_new),
        },
        Spec {
            kind: "transient",
            name: "Transient shaper",
            group: "Dynamics",
            help: "Makes hits sharper or softer, and tails longer or shorter.",
            params: vec![
                p("attack", "Attack", -15.0, 15.0, 0.0, Db),
                p("sustain", "Sustain", -24.0, 24.0, 0.0, Db),
                p("out", "Output", -12.0, 12.0, 0.0, Db),
            ],
            presets: &[
                ("Snappier click", &[("attack", 8.0), ("sustain", -9.0)]),
                ("Softer hit", &[("attack", -9.0)]),
                ("Shorter room", &[("sustain", -14.0)]),
            ],
            side: false,
            make: crate::Make::Own(transient_new),
        },
        Spec {
            kind: "multiband",
            name: "Multiband compressor",
            group: "Dynamics",
            help: "Compresses lows, mids and highs separately.",
            params: vec![
                p("low", "Low / mid", 60.0, 800.0, 200.0, Hz).log(),
                p("high", "Mid / high", 1200.0, 10000.0, 3000.0, Hz).log(),
                p("t1", "Low threshold", -60.0, 0.0, -24.0, Db),
                p("t2", "Mid threshold", -60.0, 0.0, -24.0, Db),
                p("t3", "High threshold", -60.0, 0.0, -30.0, Db),
                p("ratio", "Ratio", 1.0, 10.0, 2.5, Ratio).log(),
                p("amount", "Amount", 0.0, 1.0, 1.0, Percent),
                p("out", "Output", -12.0, 18.0, 0.0, Db),
            ],
            presets: &[
                ("Polish", &[("amount", 0.6), ("out", 2.0)]),
                ("Dense", &[("t1", -30.0), ("t2", -32.0), ("t3", -36.0), ("ratio", 4.0), ("out", 6.0)]),
            ],
            side: false,
            make: crate::Make::Own(multiband_new),
        },
        Spec {
            kind: "deess",
            name: "De-esser",
            group: "Dynamics",
            help: "Softens sharp S sounds in a voice.",
            params: vec![
                p("freq", "From", 2500.0, 12000.0, 5500.0, Hz).log(),
                p("sense", "Allow", -24.0, 24.0, -3.0, Db),
                p("range", "At most", 0.0, 24.0, 8.0, Db),
            ],
            presets: &[("Light", &[("range", 4.0)]), ("Strong", &[("sense", -9.0), ("range", 14.0)])],
            side: false,
            make: crate::Make::Own(deess_new),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, test::*};

    #[test]
    fn the_compressor_follows_its_ratio() {
        // A sine at -6 dB peak, 12 dB over a -18 dB threshold at 4:1, should lose 9 dB.
        let set = [("threshold", -18.0), ("ratio", 4.0), ("knee", 0.0), ("attack", 0.1), ("release", 2000.0)];
        let mut fx = make("compressor", &set);
        let mut l = sine(1000.0, gain(-6.0), 96000);
        let mut r = l.clone();
        run(&mut *fx, &mut l, &mut r, 64);
        let cut = db(rms(&l[48000..]) * 2f32.sqrt()) + 6.0;
        assert!((cut + 9.0).abs() < 0.4, "cut {cut}");
        assert!((fx.reduction() - 9.0).abs() < 0.4);
        assert_eq!(compress(-30.0, -18.0, 4.0, 6.0), 0.0);
        assert!((compress(-18.0, -18.0, 4.0, 6.0) - 0.5625).abs() < 1e-4);
    }

    #[test]
    fn another_track_can_drive_the_compressor() {
        let mut fx = make("compressor", &[("threshold", -40.0), ("ratio", 10.0), ("attack", 1.0)]);
        let loud = sine(1000.0, 0.5, 64);
        let (mut l, mut r) = (vec![0.001; 64], vec![0.001; 64]);
        for _ in 0..200 {
            l.fill(0.001);
            r.fill(0.001);
            fx.run(&mut l, &mut r, Some((&loud, &loud)));
        }
        assert!(l[63] < 0.00005);
    }

    #[test]
    fn the_limiter_never_passes_its_ceiling() {
        let mut rng = Rng::new(3);
        let mut fx = make("limiter", &[("gain", 18.0), ("ceiling", -1.0), ("release", 30.0)]);
        // Bursts, plus a tone at a quarter of the rate whose real peaks lie between samples.
        let mut l: Vec<f32> = (0..96000)
            .map(|i| {
                if i < 48000 {
                    rng.both() * if (i / 3000) % 2 == 0 { 1.0 } else { 0.05 }
                } else {
                    ((i as f32 + 0.5) * std::f32::consts::FRAC_PI_2).sin()
                }
            })
            .collect();
        let mut r = l.clone();
        run(&mut *fx, &mut l, &mut r, 64);
        let mut tp = TruePeak::default();
        let peak = l.iter().map(|x| tp.next(*x)).fold(0.0, f32::max);
        assert!(peak <= gain(-1.0) * 1.02, "true peak {} dB", db(peak));
        assert!(peak > gain(-2.0));
    }

    #[test]
    fn a_quiet_signal_passes_the_limiter_untouched_but_later() {
        let mut fx = make("limiter", &[]);
        let src = sine(440.0, 0.1, 4800);
        let (mut l, mut r) = (src.clone(), src.clone());
        run(&mut *fx, &mut l, &mut r, 64);
        let d = fx.latency();
        for i in d..4800 {
            assert!((l[i] - src[i - d]).abs() < 1e-5, "at {i}");
        }
    }

    #[test]
    fn the_true_peak_meter_sees_between_samples() {
        // A sine at a quarter of the rate, sampled 45 degrees off its peaks, reads 3 dB low.
        let mut tp = TruePeak::default();
        let peak = (0..4000).map(|i| tp.next(((i as f32 + 0.5) * std::f32::consts::FRAC_PI_2).sin())).skip(100).fold(0.0, f32::max);
        assert!(db(peak).abs() < 0.2, "{} dB", db(peak));
    }

    #[test]
    fn the_gate_opens_and_closes() {
        let mut fx = make("gate", &[("threshold", -40.0), ("range", -60.0), ("hold", 0.0), ("release", 20.0)]);
        let mut l = [sine(500.0, 0.5, 24000), sine(500.0, 0.001, 24000)].concat();
        let mut r = l.clone();
        run(&mut *fx, &mut l, &mut r, 64);
        assert!(db(rms(&l[4000..20000]) / 0.3536).abs() < 0.1);
        assert!(db(rms(&l[44000..]) / 0.000_707) < -59.0);
    }

    #[test]
    fn the_bands_add_up_again() {
        for hz in [50.0, 200.0, 800.0, 3000.0, 12000.0] {
            let d = response("multiband", &[("amount", 0.0)], hz);
            assert!(d.abs() < 0.1, "multiband {hz}: {d}");
            let d = response("deess", &[("range", 0.0)], hz);
            assert!(d.abs() < 0.1, "deess {hz}: {d}");
        }
    }

    #[test]
    fn attacks_can_be_sharpened() {
        let hit = |set: &[(&str, f32)]| {
            let mut fx = make("transient", set);
            let mut l: Vec<f32> = sine(300.0, 0.3, 24000)
                .iter()
                .enumerate()
                .map(|(i, x)| if i < 9600 { 0.0 } else { x * (-((i - 9600) as f32) / 6000.0).exp() })
                .collect();
            let mut r = l.clone();
            run(&mut *fx, &mut l, &mut r, 64);
            (rms(&l[9600..10100]), rms(&l[16000..20000]))
        };
        let (flat, sharp, short) = (hit(&[]), hit(&[("attack", 12.0)]), hit(&[("sustain", -20.0)]));
        assert!(sharp.0 > flat.0 * 1.4 && (sharp.1 / flat.1 - 1.0).abs() < 0.1);
        assert!(short.1 < flat.1 * 0.7);
    }
}
