//! One place in a chain of effects: bypass, dry/wet mix and delay matching.

use crate::{Fx, Line, Side, Smooth, Spec, smooth_k};

pub struct Slot {
    pub fx: Box<dyn Fx>,
    mix: Smooth,
    on: bool,
    amount: f32,
    k: f32,
    dry: [Line; 2],
    latency: usize,
}

impl Slot {
    pub fn new(spec: &Spec, rate: f32) -> Self {
        let fx = spec.make(rate);
        let latency = fx.latency();
        Slot {
            fx,
            mix: Smooth::new(1.0),
            on: true,
            amount: 1.0,
            k: smooth_k(8.0, rate),
            dry: [Line::new(latency + 2), Line::new(latency + 2)],
            latency,
        }
    }

    pub fn set_mix(&mut self, on: bool, amount: f32) {
        (self.on, self.amount) = (on, amount);
        self.mix.set(if on { amount.clamp(0.0, 1.0) } else { 0.0 });
    }
    pub fn jump(&mut self) {
        self.mix.jump();
    }
    pub fn latency(&self) -> usize {
        self.latency
    }
    pub fn is_on(&self) -> bool {
        self.on
    }

    /// The untouched sound is delayed to match, so mixing never smears it, and
    /// a bypassed effect keeps the track in time.
    pub fn run(&mut self, l: &mut [f32], r: &mut [f32], side: Side) {
        let n = l.len();
        let mut dry = [[0.0f32; crate::BLOCK]; 2];
        for (ch, buf) in [&*l, &*r].into_iter().enumerate() {
            for i in 0..n {
                self.dry[ch].push(buf[i]);
                dry[ch][i] = self.dry[ch].get(self.latency);
            }
        }
        let idle = self.mix.value() < 1e-4 && self.mix.target() == 0.0;
        if idle {
            self.mix.jump();
            l.copy_from_slice(&dry[0][..n]);
            r.copy_from_slice(&dry[1][..n]);
            return;
        }
        self.fx.run(l, r, side);
        if self.mix.value() > 0.9999 && self.mix.target() == 1.0 {
            return;
        }
        for i in 0..n {
            let m = self.mix.next(self.k);
            l[i] = dry[0][i] + (l[i] - dry[0][i]) * m;
            r[i] = dry[1][i] + (r[i] - dry[1][i]) * m;
        }
    }

    pub fn reset(&mut self) {
        self.fx.reset();
        self.mix.jump();
        self.dry.iter_mut().for_each(|d| d.clear());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{specs, test::*};

    #[test]
    fn a_bypassed_effect_changes_nothing_but_time() {
        for s in specs() {
            let mut slot = Slot::new(s, RATE);
            slot.set_mix(false, 1.0);
            slot.reset();
            let src = sine(333.0, 0.4, 9600);
            let (mut l, mut r) = (src.clone(), src.clone());
            for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                slot.run(a, b, None);
            }
            let d = slot.latency();
            assert!((d..9600).all(|i| l[i] == src[i - d]), "{}", s.kind);
        }
    }

    #[test]
    fn switching_an_effect_does_not_click() {
        let mut slot = Slot::new(crate::spec("tone").unwrap(), RATE);
        slot.fx.set(0, 12.0);
        slot.reset();
        let mut l = sine(150.0, 0.2, 24000);
        let mut r = l.clone();
        for (i, (a, b)) in l.chunks_mut(64).zip(r.chunks_mut(64)).enumerate() {
            slot.set_mix(!(100..200).contains(&i), 1.0);
            slot.run(a, b, None);
        }
        let jump = l[1000..].windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.005, "{jump}");
    }
}
