//! Finding out what a sound is like: waveform overviews, hits, tempo, spectrum.

use crate::{db, filter::*};
use realfft::{RealFftPlanner, num_complex::Complex32};

/// Samples summarised by one entry at the finest level.
pub const BIN: usize = 128;
/// Each level has this many times fewer entries than the one before.
pub const STEP: usize = 4;

/// One column of a drawn waveform.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Peak {
    pub min: f32,
    pub max: f32,
    pub rms: f32,
    /// Share of energy that is low, middle and high.
    pub tone: [f32; 3],
}

impl Peak {
    fn join(list: &[Peak]) -> Peak {
        let n = list.len().max(1) as f32;
        let mut p = Peak { min: f32::MAX, max: f32::MIN, ..Peak::default() };
        let mut power = 1e-12;
        for q in list {
            p.min = p.min.min(q.min);
            p.max = p.max.max(q.max);
            let e = q.rms * q.rms;
            p.rms += e / n;
            power += e;
            for i in 0..3 {
                p.tone[i] += q.tone[i] * e;
            }
        }
        p.rms = p.rms.sqrt();
        p.tone.iter_mut().for_each(|t| *t /= power);
        p
    }
}

/// A waveform at several zoom levels.
#[derive(Clone, Debug, Default)]
pub struct Peaks {
    pub levels: Vec<Vec<Peak>>,
}

impl Peaks {
    pub fn new(x: &[f32], rate: f32) -> Self {
        let (lo, hi) = (pole_k(250.0, rate), pole_k(3500.0, rate));
        let (mut a, mut b) = (Pole::default(), Pole::default());
        let mut base = Vec::with_capacity(x.len() / BIN + 1);
        for c in x.chunks(BIN) {
            let mut p = Peak { min: f32::MAX, max: f32::MIN, ..Peak::default() };
            let mut e = [1e-12f32; 3];
            for &v in c {
                p.min = p.min.min(v);
                p.max = p.max.max(v);
                p.rms += v * v;
                let low = a.low(v, lo);
                let mid = b.low(v, hi);
                e[0] += low * low;
                e[1] += (mid - low).powi(2);
                e[2] += (v - mid).powi(2) * 2.0;
            }
            p.rms = (p.rms / c.len() as f32).sqrt();
            let sum: f32 = e.iter().sum();
            p.tone = e.map(|v| v / sum);
            base.push(p);
        }
        let mut levels = vec![base];
        while let Some(last) = levels.last()
            && last.len() > 512
        {
            let next = last.chunks(STEP).map(Peak::join).collect();
            levels.push(next);
        }
        Peaks { levels }
    }

    /// The summary of samples `a..b`.
    pub fn range(&self, a: f64, b: f64) -> Option<Peak> {
        let span = (b - a).max(1.0);
        let mut level = 0;
        while level + 1 < self.levels.len() && (BIN * STEP.pow(level as u32 + 1)) as f64 <= span * 1.01 {
            level += 1;
        }
        let list = self.levels.get(level)?;
        let size = (BIN * STEP.pow(level as u32)) as f64;
        let i = (a / size).floor().max(0.0) as usize;
        let j = ((b / size).ceil() as usize).max(i + 1).min(list.len());
        if i >= j { None } else { Some(Peak::join(&list[i..j])) }
    }
}

/// How much new sound appears in each hop, and the hop length in samples.
pub fn flux(x: &[f32], rate: f32) -> (Vec<f32>, usize) {
    let n = 1024;
    let hop = (rate / 200.0) as usize;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
    let (mut buf, mut out) = (fft.make_input_vec(), fft.make_output_vec());
    let mut last = vec![0f32; out.len()];
    let mut list = Vec::with_capacity(x.len() / hop + 1);
    for start in (0..x.len()).step_by(hop) {
        for (i, b) in buf.iter_mut().enumerate() {
            // Centred, so a hit shows up where it is and not early.
            let k = start as i64 + i as i64 - n as i64 / 2;
            *b = usize::try_from(k).ok().and_then(|k| x.get(k)).copied().unwrap_or(0.0) * window[i];
        }
        let _ = fft.process(&mut buf, &mut out);
        let mut sum = 0.0;
        for (l, c) in last.iter_mut().zip(&out) {
            let m = (1.0 + 30.0 * c.norm() / n as f32 * 4.0).ln();
            sum += (m - *l).max(0.0);
            *l = m;
        }
        list.push(sum / out.len() as f32);
    }
    (list, hop)
}

/// Sample positions where something starts, loudest changes first decided by
/// `sense` from 0 (only big hits) to 1 (everything).
pub fn hits(x: &[f32], rate: f32, sense: f32) -> Vec<usize> {
    let (f, hop) = flux(x, rate);
    let top = f.iter().copied().fold(0.0, f32::max);
    if top < 1e-4 {
        return vec![];
    }
    let floor = top * (0.35 - 0.32 * sense.clamp(0.0, 1.0));
    let near = 12;
    let mut out: Vec<usize> = vec![];
    for i in 0..f.len() {
        let (a, b) = (i.saturating_sub(near), (i + near + 1).min(f.len()));
        let mean = f[a..b].iter().sum::<f32>() / (b - a) as f32;
        let peak = f[i.saturating_sub(3)..(i + 4).min(f.len())].iter().all(|v| *v <= f[i]);
        if !(peak && f[i] > floor && f[i] > mean * 1.4) {
            continue;
        }
        // Settle on the exact rise: the steepest climb of the level nearby.
        let from = (i * hop).saturating_sub(hop * 3);
        let to = (i * hop + hop * 3).min(x.len());
        let loud = x[from..to].iter().fold(0f32, |m, v| m.max(v.abs()));
        let at = x[from..to].iter().position(|v| v.abs() > loud * 0.25).map_or(i * hop, |p| from + p);
        if out.last().is_none_or(|l| at > l + (rate * 0.04) as usize) {
            out.push(at);
        }
    }
    out
}

/// Beats per minute and where the first beat falls, in seconds.
pub fn tempo(x: &[f32], rate: f32) -> Option<(f64, f64)> {
    let (f, hop) = flux(x, rate);
    let fps = rate as f64 / hop as f64;
    if f.len() < (fps * 3.0) as usize {
        return None;
    }
    let mean = f.iter().sum::<f32>() / f.len() as f32;
    let g: Vec<f32> = f.iter().map(|v| (v - mean).max(0.0)).collect();
    let auto = |lag: f64| {
        let (i, w) = (lag as usize, lag.fract() as f32);
        let end = g.len().saturating_sub(i + 1);
        (0..end).map(|k| g[k] * (g[k + i] * (1.0 - w) + g[k + i + 1] * w)).sum::<f32>() / end.max(1) as f32
    };
    let base = auto(0.0).max(1e-12);
    // A true beat also matches two and four beats later. People hear 120 first.
    let score = |bpm: f64| {
        let lag = 60.0 / bpm * fps;
        let near = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp() as f32;
        (auto(lag) + 0.6 * auto(lag * 2.0) + 0.4 * auto(lag * 4.0)) / base * near
    };
    let best = |from: f64, to: f64, step: f64| {
        let n = ((to - from) / step) as usize;
        (0..=n).map(|i| from + i as f64 * step).map(|b| (b, score(b))).max_by(|a, b| a.1.total_cmp(&b.1))
    };
    let (rough, s) = best(60.0, 200.0, 0.5)?;
    if s < 0.15 {
        return None;
    }
    let (mut bpm, _) = best(rough - 1.0, rough + 1.0, 0.02)?;
    // Long recordings allow a finer look, using beats far apart.
    let far = ((g.len() as f64 * 0.7) / (60.0 / bpm * fps)).floor().min(32.0);
    if far >= 8.0 {
        let fine = (0..=80).map(|i| bpm - 0.4 + i as f64 * 0.01);
        bpm = fine.map(|b| (b, auto(60.0 / b * fps * far))).max_by(|a, b| a.1.total_cmp(&b.1))?.0;
    }
    if (bpm - bpm.round()).abs() < 0.06 {
        bpm = bpm.round();
    }
    let lag = 60.0 / bpm * fps;
    let phase = (0..lag as usize).max_by(|a, b| {
        let sum = |p: usize| (0..).map(|k| (p as f64 + k as f64 * lag) as usize).take_while(|i| *i < g.len()).map(|i| g[i]).sum::<f32>();
        sum(*a).total_cmp(&sum(*b))
    })?;
    Some((bpm, phase as f64 / fps))
}

/// Short facts used for searching and comparing sounds.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Features {
    pub secs: f32,
    pub peak_db: f32,
    pub rms_db: f32,
    /// Average pitch height in hertz: dull is low, sharp is high.
    pub bright: f32,
    /// From 0, a clear tone, to 1, pure noise.
    pub noisy: f32,
    /// Where the loudest moment is, from 0 to 1.
    pub peak_at: f32,
    /// Energy in 12 bands from low to high, each relative to the loudest.
    pub bands: [f32; 12],
}

pub fn features(x: &[f32], rate: f32) -> Features {
    if x.is_empty() {
        return Features::default();
    }
    let n = 2048;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let (mut buf, mut out) = (fft.make_input_vec(), vec![Complex32::default(); n / 2 + 1]);
    let mut power = vec![0f32; n / 2 + 1];
    let hop = (x.len() / 200).max(n / 2);
    for start in (0..x.len()).step_by(hop) {
        for (i, b) in buf.iter_mut().enumerate() {
            let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos();
            *b = x.get(start + i).copied().unwrap_or(0.0) * w;
        }
        let _ = fft.process(&mut buf, &mut out);
        power.iter_mut().zip(&out).for_each(|(p, c)| *p += c.norm_sqr());
    }
    let total: f32 = power.iter().sum::<f32>().max(1e-12);
    let hz = |k: usize| k as f32 * rate / n as f32;
    let bright = power.iter().enumerate().map(|(k, p)| hz(k) * p).sum::<f32>() / total;
    let mean_log = power[1..].iter().map(|p| (p + 1e-12).ln()).sum::<f32>() / (power.len() - 1) as f32;
    let noisy = (mean_log.exp() / (total / power.len() as f32)).clamp(0.0, 1.0);
    let mut bands = [0f32; 12];
    for (k, p) in power.iter().enumerate().skip(1) {
        let b = ((hz(k) / 30.0).log2() * 12.0 / 9.4).clamp(0.0, 11.0) as usize;
        bands[b] += p;
    }
    let top = bands.iter().copied().fold(1e-12, f32::max);
    bands.iter_mut().for_each(|b| *b = (db((*b / top).sqrt()).max(-60.0) + 60.0) / 60.0);
    let (at, peak) = x.iter().enumerate().fold((0, 0f32), |m, (i, v)| if v.abs() > m.1 { (i, v.abs()) } else { m });
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
    Features {
        secs: x.len() as f32 / rate,
        peak_db: db(peak).max(-96.0),
        rms_db: db(rms).max(-96.0),
        bright,
        noisy,
        peak_at: at as f32 / x.len() as f32,
        bands,
    }
}

impl Features {
    /// 0 is the same kind of sound; larger is less alike.
    pub fn distance(&self, o: &Features) -> f32 {
        let bands: f32 = self.bands.iter().zip(&o.bands).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / 12.0;
        let ratio = |a: f32, b: f32| (a.max(1e-3) / b.max(1e-3)).log2();
        (bands * 6.0
            + (ratio(self.secs, o.secs) * 0.35).powi(2)
            + (ratio(self.bright, o.bright) * 0.3).powi(2)
            + (self.noisy.sqrt() - o.noisy.sqrt()).powi(2)
            + (self.peak_at - o.peak_at).powi(2) * 0.5
            + ((self.peak_db - self.rms_db - o.peak_db + o.rms_db) / 24.0).powi(2))
        .sqrt()
    }
}

/// Stretches quieter than `floor_db`, at least `shortest` seconds long, as
/// sample ranges.
pub fn silences(x: &[f32], rate: f32, floor_db: f32, shortest: f32) -> Vec<(usize, usize)> {
    let block = (rate * 0.005) as usize;
    let floor = crate::gain(floor_db);
    let need = (shortest * rate) as usize;
    let mut out = vec![];
    let mut start = None;
    for (i, c) in x.chunks(block).enumerate() {
        let quiet = c.iter().all(|v| v.abs() < floor);
        match (quiet, start) {
            (true, None) => start = Some(i * block),
            (false, Some(s)) => {
                if i * block - s >= need {
                    out.push((s, i * block));
                }
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start
        && x.len() - s >= need
    {
        out.push((s, x.len()));
    }
    out
}

/// A picture of a whole sound: time to the right, pitch upwards.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Row by row from the top. 0 is silent, 255 is full level.
    pub px: Vec<u8>,
}

impl Picture {
    pub const LOW: f32 = 40.0;
    pub const HIGH: f32 = 18_000.0;

    pub fn new(x: &[f32], rate: f32) -> Self {
        const N: usize = 2048;
        let height = 128;
        let hop = (x.len() / 3000).max(384);
        let width = (x.len() / hop).max(1);
        let window: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect();
        let edge = |row: usize| Self::LOW * (Self::HIGH / Self::LOW).powf(1.0 - row as f32 / height as f32) * N as f32 / rate;
        let mut columns = vec![0u8; width * height];
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).max(1);
        let part = width.div_ceil(cores).max(1);
        std::thread::scope(|s| {
            for (k, out) in columns.chunks_mut(part * height).enumerate() {
                let (window, edge) = (&window, &edge);
                s.spawn(move || {
                    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(N);
                    let (mut buf, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
                    for (c, col) in out.chunks_mut(height).enumerate() {
                        let mid = (k * part + c) as i64 * hop as i64 + hop as i64 / 2;
                        for (i, b) in buf.iter_mut().enumerate() {
                            let at = mid + i as i64 - N as i64 / 2;
                            *b = usize::try_from(at).ok().and_then(|a| x.get(a)).copied().unwrap_or(0.0) * window[i];
                        }
                        let _ = fft.process(&mut buf, &mut spec);
                        for (row, px) in col.iter_mut().enumerate() {
                            let (hi, lo) = (edge(row), edge(row + 1));
                            let (i, j) = (lo as usize, (hi.ceil() as usize).max(lo as usize + 1).min(spec.len()));
                            let power = spec[i.min(j - 1)..j].iter().map(|c| c.norm_sqr()).fold(0.0, f32::max);
                            // Higher sounds carry less energy, so they are lifted a little.
                            let level = db(power.sqrt() * 4.0 / N as f32) + 3.0 * (hi * rate / N as f32 / 1000.0).log2().clamp(-2.0, 4.0);
                            *px = ((level + 84.0) / 78.0 * 255.0).clamp(0.0, 255.0) as u8;
                        }
                    }
                });
            }
        });
        let mut px = vec![0u8; width * height];
        for (x, col) in columns.chunks(height).enumerate() {
            col.iter().enumerate().for_each(|(y, v)| px[y * width + x] = *v);
        }
        Picture { width, height, px }
    }
}

/// A running spectrum for the display, in decibels on a musical scale.
pub struct Spectrum {
    fft: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    ring: Vec<f32>,
    at: usize,
    buf: Vec<f32>,
    out: Vec<Complex32>,
    rate: f32,
    pub bars: Vec<f32>,
}

impl Spectrum {
    pub const LOW: f32 = 20.0;
    pub const HIGH: f32 = 20000.0;

    pub fn new(rate: f32, bars: usize) -> Self {
        let n = 4096;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        Spectrum { buf: fft.make_input_vec(), out: fft.make_output_vec(), fft, ring: vec![0.0; n], at: 0, rate, bars: vec![-100.0; bars] }
    }
    pub fn push(&mut self, x: f32) {
        self.ring[self.at] = x;
        self.at = (self.at + 1) % self.ring.len();
    }
    /// `fall` is how many decibels the bars may drop in this step.
    pub fn update(&mut self, fall: f32) {
        let n = self.ring.len();
        for i in 0..n {
            self.buf[i] = self.ring[(self.at + i) % n] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos());
        }
        let _ = self.fft.process(&mut self.buf, &mut self.out);
        let count = self.bars.len() as f32;
        let hz = |b: f32| Self::LOW * (Self::HIGH / Self::LOW).powf(b / count);
        for (b, bar) in self.bars.iter_mut().enumerate() {
            let (lo, hi) = (hz(b as f32) * n as f32 / self.rate, hz(b as f32 + 1.0) * n as f32 / self.rate);
            let (i, j) = (lo as usize, (hi.ceil() as usize).max(lo as usize + 1).min(self.out.len()));
            let power = self.out[i.min(j - 1)..j].iter().map(|c| c.norm_sqr()).fold(0.0, f32::max);
            let level = db(power.sqrt() * 4.0 / n as f32).max(-100.0);
            *bar = level.max(*bar - fall);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rng, test::*};

    fn clicks(bpm: f64, secs: f64, start: f64) -> Vec<f32> {
        let mut x = vec![0f32; (secs * 48000.0) as usize];
        let mut rng = Rng::new(2);
        let mut t = start;
        while t < secs - 0.05 {
            let i = (t * 48000.0) as usize;
            for k in 0..2000 {
                x[i + k] += rng.both() * 0.6 * (-(k as f32) / 300.0).exp();
            }
            t += 60.0 / bpm;
        }
        x
    }

    #[test]
    fn hits_are_found_where_they_are() {
        let x = clicks(100.0, 6.0, 0.25);
        let h = hits(&x, 48000.0, 0.5);
        assert_eq!(h.len(), 10);
        for (i, h) in h.iter().enumerate() {
            let want = (0.25 + i as f64 * 0.6) * 48000.0;
            assert!((*h as f64 - want).abs() < 48.0 * 3.0, "hit {i} off by {} ms", (*h as f64 - want) / 48.0);
        }
        assert!(hits(&vec![0.0; 48000], 48000.0, 1.0).is_empty());
    }

    #[test]
    fn tempo_is_found() {
        for bpm in [84.0, 100.0, 120.0, 128.0, 145.0, 97.3] {
            let (got, start) = tempo(&clicks(bpm, 20.0, 0.3), 48000.0).unwrap();
            assert!((got - bpm).abs() < 0.15, "{bpm}: {got}");
            assert!((start - 0.3).abs() < 0.03, "{bpm}: starts at {start}");
        }
        assert!(tempo(&vec![0.0; 480000], 48000.0).is_none());
    }

    #[test]
    fn a_waveform_summary_is_true_at_every_zoom() {
        let mut rng = Rng::new(9);
        let x: Vec<f32> = (0..200_000).map(|i| rng.both() * (i as f32 / 200_000.0)).collect();
        let p = Peaks::new(&x, 48000.0);
        assert!(p.levels.len() > 1);
        for (a, b) in [(0usize, 512usize), (100_000, 102_048), (65_536, 131_072)] {
            let got = p.range(a as f64, b as f64).unwrap();
            let max = x[a..b].iter().copied().fold(f32::MIN, f32::max);
            assert!(got.max >= max && got.max < max * 1.2 + 0.01, "{a}..{b}: {} against {max}", got.max);
        }
        let low = Peaks::new(&sine(60.0, 0.5, 48000), 48000.0).range(24000.0, 30000.0).unwrap().tone;
        let high = Peaks::new(&sine(9000.0, 0.5, 48000), 48000.0).range(24000.0, 30000.0).unwrap().tone;
        assert!(low[0] > 0.8 && high[2] > 0.7, "{low:?} {high:?}");
    }

    #[test]
    fn alike_sounds_are_close() {
        let mut rng = Rng::new(4);
        let mut hiss = |n: usize| (0..n).map(|_| rng.both() * 0.3).collect::<Vec<f32>>();
        let (a, b) = (features(&hiss(24000), 48000.0), features(&hiss(26000), 48000.0));
        let t = features(&sine(200.0, 0.5, 24000), 48000.0);
        assert!(a.distance(&b) * 5.0 < a.distance(&t), "alike {}, unlike {}", a.distance(&b), a.distance(&t));
        assert!(a.noisy > 0.5 && t.noisy < 0.05 && (t.bright - 200.0).abs() < 40.0);
    }

    #[test]
    fn silence_is_found() {
        let x = [sine(300.0, 0.5, 48000), vec![0.0; 24000], sine(300.0, 0.5, 48000)].concat();
        let s = silences(&x, 48000.0, -50.0, 0.2);
        assert_eq!(s.len(), 1);
        assert!(s[0].0.abs_diff(48000) < 500 && s[0].1.abs_diff(72000) < 500);
    }

    #[test]
    fn the_picture_shows_pitch_and_time() {
        let x = [vec![0.0; 24000], sine(1000.0, 0.5, 24000)].concat();
        let p = Picture::new(&x, 48000.0);
        let at = |x: f32| {
            let c = (p.width as f32 * x) as usize;
            (0..p.height).map(|y| p.px[y * p.width + c]).enumerate().max_by_key(|v| v.1).unwrap()
        };
        assert!(at(0.2).1 < 5);
        let row = p.height as f32 * (1.0 - (1000.0f32 / Picture::LOW).ln() / (Picture::HIGH / Picture::LOW).ln());
        assert!((at(0.8).0 as f32 - row).abs() < 2.5, "{} instead of {row}", at(0.8).0);
    }

    #[test]
    fn the_spectrum_reads_true_levels() {
        let mut s = Spectrum::new(48000.0, 60);
        sine(1000.0, 0.5, 8192).iter().for_each(|x| s.push(*x));
        s.update(100.0);
        let top = s.bars.iter().copied().fold(-200.0, f32::max);
        assert!((top + 6.0).abs() < 1.5, "{top}");
    }
}
