//! Mending single damaged samples: clicks, and peaks cut off by clipping.

use crate::{Fx, Side, Spec, Unit::*, p};

/// Samples kept back, so that a damaged stretch can be seen whole.
const LOOK: usize = 256;
/// Longer stretches are left alone: guessing them would sound worse.
const LONGEST: usize = 96;

struct Mend<const CLIP: bool> {
    buf: [[f32; LOOK * 2]; 2],
    bad: [[bool; LOOK * 2]; 2],
    at: usize,
    sense: f32,
    ceiling: f32,
    /// Usual size of what a smooth curve does not explain.
    usual: [f32; 2],
    warm: usize,
    k: f32,
    mended: f32,
}

fn mend_new<const C: bool>(rate: f32) -> Box<dyn Fx> {
    let bad = [[false; LOOK * 2]; 2];
    Box::new(Mend::<C> {
        buf: [[0.0; LOOK * 2]; 2],
        bad,
        at: 0,
        sense: 10.0,
        ceiling: 0.98,
        usual: [0.0; 2],
        warm: 0,
        k: crate::smooth_k(12.0, rate),
        mended: 0.0,
    })
}

impl<const C: bool> Mend<C> {
    fn i(&self, back: usize) -> usize {
        (self.at + LOOK * 2 - back) % (LOOK * 2)
    }

    /// Draws a smooth curve across `len` bad samples. Two good ones have come
    /// after them, so the slope on both sides is known.
    fn bridge(&mut self, ch: usize, len: usize) {
        let v = |b: usize| self.buf[ch][self.i(b)];
        let l = (len + 1) as f32;
        let (p0, p1) = (v(len + 2), v(1));
        let (m0, m1) = ((p0 - v(len + 3)) * l, (v(0) - p1) * l);
        for b in 2..len + 2 {
            let x = (len + 2 - b) as f32 / l;
            let (x2, x3) = (x * x, x * x * x);
            let y = (2.0 * x3 - 3.0 * x2 + 1.0) * p0 + (x3 - 2.0 * x2 + x) * m0 + (3.0 * x2 - 2.0 * x3) * p1 + (x3 - x2) * m1;
            let i = self.i(b);
            // A cut peak was at least as high as where it was cut.
            let old = self.buf[ch][i];
            self.buf[ch][i] = if !C {
                y
            } else if old >= 0.0 {
                y.max(old)
            } else {
                y.min(old)
            };
            self.bad[ch][i] = false;
        }
        self.mended = 12.0;
    }
}

impl<const C: bool> Fx for Mend<C> {
    fn set(&mut self, _: usize, v: f32) {
        if C { self.ceiling = crate::gain(v) } else { self.sense = 40.0 / v.max(1.0) + 3.0 }
    }
    fn run(&mut self, l: &mut [f32], r: &mut [f32], _: Side) {
        self.mended *= 0.98;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            self.at = (self.at + 1) % (LOOK * 2);
            self.warm = (self.warm + 1).min(4000);
            for (ch, x) in [a, b].into_iter().enumerate() {
                let i = self.at;
                self.buf[ch][i] = *x;
                let v = |b: usize| self.buf[ch][self.i(b)];
                let damaged = if C {
                    x.abs() >= self.ceiling
                } else {
                    // The third difference is tiny for music and huge for a click.
                    let e = (v(0) - 3.0 * v(1) + 3.0 * v(2) - v(3)).abs();
                    let learning = self.warm < 1000;
                    let hit = !learning && e > self.usual[ch] * self.sense + 1e-4;
                    // Damage must not count as usual, or the next click is missed.
                    let (seen, k) = if learning { (e, 0.01) } else { (e.min(self.usual[ch] * 3.0 + 1e-6), self.k * 0.1) };
                    self.usual[ch] += (seen - self.usual[ch]) * k;
                    hit
                };
                self.bad[ch][i] = damaged;
                if !damaged && !self.bad[ch][self.i(1)] {
                    let mut n = 0;
                    while n < LONGEST && self.bad[ch][self.i(n + 2)] {
                        n += 1;
                    }
                    if n == LONGEST {
                        for b in 2..LOOK {
                            let i = self.i(b);
                            self.bad[ch][i] = false;
                        }
                    } else if n > 0 {
                        self.bridge(ch, n);
                    }
                }
                *x = self.buf[ch][self.i(LOOK)];
            }
        }
    }
    fn reset(&mut self) {
        self.buf = [[0.0; LOOK * 2]; 2];
        self.bad = [[false; LOOK * 2]; 2];
        (self.usual, self.warm, self.mended) = ([0.0; 2], 0, 0.0);
    }
    fn latency(&self) -> usize {
        LOOK
    }
    fn reduction(&self) -> f32 {
        self.mended
    }
}

pub(crate) fn specs() -> Vec<Spec> {
    vec![
        Spec {
            kind: "declick",
            name: "Click removal",
            group: "Repair",
            help: "Removes ticks, mouth clicks and record crackle. The bar lights up when something is mended.",
            params: vec![p("sense", "Strength", 1.0, 20.0, 5.0, None).log()],
            presets: &[("Careful", &[("sense", 2.5)]), ("Old record", &[("sense", 12.0)])],
            side: false,
            make: crate::Make::Own(mend_new::<false>),
        },
        Spec {
            kind: "declip",
            name: "Clipping repair",
            group: "Repair",
            help: "Rounds off peaks that were cut flat by recording too loud. Set the level to where they are cut, and turn the clip down to make room.",
            params: vec![p("level", "Cut at", -24.0, 0.0, -0.2, Db)],
            presets: &[],
            side: false,
            make: crate::Make::Own(mend_new::<true>),
        },
    ]
}

#[cfg(test)]
mod tests {
    use crate::{Rng, db, test::*};

    fn off(a: &[f32], b: &[f32], d: usize) -> f32 {
        let n = a.len() - d;
        rms(&(4800..n).map(|i| a[i + d] - b[i]).collect::<Vec<_>>())
    }

    #[test]
    fn clicks_go_and_music_stays() {
        let clean: Vec<f32> = sine(330.0, 0.3, 96000).iter().zip(sine(1870.0, 0.1, 96000)).map(|(a, b)| a + b).collect();
        let mut x = clean.clone();
        let mut rng = Rng::new(6);
        for k in 0..30 {
            let at = 6000 + k * 2900 + (rng.unit() * 500.0) as usize;
            (0..3).for_each(|i| x[at + i] += rng.both() * 0.8);
        }
        let before = off(&x, &clean, 0);
        let (mut l, mut r) = (x.clone(), x);
        let mut fx = make("declick", &[]);
        run(&mut *fx, &mut l, &mut r, 64);
        let after = off(&l, &clean, fx.latency());
        assert!(db(after / before) < -18.0, "clicks fell by only {} dB", -db(after / before));
        let (mut l, mut r) = (clean.clone(), clean.clone());
        let mut fx = make("declick", &[]);
        run(&mut *fx, &mut l, &mut r, 64);
        assert!(off(&l, &clean, fx.latency()) < 1e-5, "it changes clean sound");
    }

    #[test]
    fn cut_peaks_are_rounded_again() {
        let clean = sine(220.0, 0.8, 48000);
        let x: Vec<f32> = clean.iter().map(|v| v.clamp(-0.5, 0.5)).collect();
        let before = off(&x, &clean, 0);
        let (mut l, mut r) = (x.clone(), x);
        let mut fx = make("declip", &[("level", -6.1)]);
        run(&mut *fx, &mut l, &mut r, 64);
        let after = off(&l, &clean, fx.latency());
        assert!(db(after / before) < -8.0, "only {} dB better", -db(after / before));
    }
}
