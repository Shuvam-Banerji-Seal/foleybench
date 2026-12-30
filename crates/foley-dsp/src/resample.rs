//! High-quality conversion between sample rates, done once at import.

/// Zero crossings on each side of the filter. More means a steeper cut.
const WIDTH: usize = 48;
const BETA: f64 = 12.0;
/// Filter positions between two samples; values between them are interpolated.
const PHASES: usize = 1024;

fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-14 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Converts one channel. `ratio` is the new rate divided by the old one.
pub fn resample(x: &[f32], ratio: f64) -> Vec<f32> {
    if (ratio - 1.0).abs() < 1e-12 || x.is_empty() {
        return x.to_vec();
    }
    // When going down, the filter gets wider to remove what no longer fits.
    let cut = ratio.min(1.0) * 0.965;
    let half = (WIDTH as f64 / cut).ceil() as usize;
    let taps = half * 2;
    let i0 = bessel(BETA);
    let mut table = vec![0f32; (PHASES + 1) * taps];
    for ph in 0..=PHASES {
        let frac = ph as f64 / PHASES as f64;
        let row = &mut table[ph * taps..][..taps];
        let mut sum = 0.0;
        for (i, t) in row.iter_mut().enumerate() {
            let d = i as f64 - (half as f64 - 1.0) - frac;
            let s = if d.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * d * cut).sin() / (std::f64::consts::PI * d * cut) };
            let w = 1.0 - (d / half as f64).powi(2);
            let v = if w > 0.0 { s * cut * bessel(BETA * w.sqrt()) / i0 } else { 0.0 };
            sum += v;
            *t = v as f32;
        }
        row.iter_mut().for_each(|t| *t /= sum as f32);
    }
    let n = (x.len() as f64 * ratio).round() as usize;
    let mut out = vec![0f32; n];
    let step = 1.0 / ratio;
    let work = |start: usize, out: &mut [f32]| {
        for (k, o) in out.iter_mut().enumerate() {
            let pos = (start + k) as f64 * step;
            let i = pos.floor();
            let ph = (pos - i) * PHASES as f64;
            let (p, f) = (ph as usize, (ph.fract()) as f32);
            let (a, b) = (&table[p * taps..][..taps], &table[(p + 1).min(PHASES) * taps..][..taps]);
            let first = i as i64 - half as i64 + 1;
            let mut sum = 0.0f32;
            if first >= 0 && first as usize + taps <= x.len() {
                let s = &x[first as usize..][..taps];
                // Eight sums side by side, which the compiler turns into one fast one.
                let mut acc = [0f32; 8];
                for ((s, a), b) in s.as_chunks::<8>().0.iter().zip(a.as_chunks::<8>().0).zip(b.as_chunks::<8>().0) {
                    for j in 0..8 {
                        acc[j] += s[j] * (a[j] + (b[j] - a[j]) * f);
                    }
                }
                sum = acc.iter().sum();
                for j in taps / 8 * 8..taps {
                    sum += s[j] * (a[j] + (b[j] - a[j]) * f);
                }
            } else {
                for j in 0..taps {
                    if let Some(s) = usize::try_from(first + j as i64).ok().and_then(|k| x.get(k)) {
                        sum += s * (a[j] + (b[j] - a[j]) * f);
                    }
                }
            }
            *o = sum;
        }
    };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let part = n.div_ceil(cores).max(1 << 14);
    std::thread::scope(|s| {
        for (i, chunk) in out.chunks_mut(part).enumerate() {
            let work = &work;
            s.spawn(move || work(i * part, chunk));
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn a_sine_stays_a_sine() {
        for (from, to) in [(44100.0, 48000.0), (96000.0, 48000.0), (48000.0, 44100.0), (22050.0, 48000.0)] {
            for hz in [100.0, 1000.0, 0.42 * f64::min(from, to)] {
                let wave = |rate: f64, n: usize| {
                    (0..n).map(|i| ((i as f64 * hz / rate).fract() * std::f64::consts::TAU).sin() as f32 * 0.5).collect::<Vec<_>>()
                };
                let got = resample(&wave(from, from as usize), to / from);
                assert_eq!(got.len(), to as usize);
                let want = wave(to, to as usize);
                let r = 4000..got.len() - 4000;
                let err = (r.clone().map(|i| ((got[i] - want[i]) as f64).powi(2)).sum::<f64>() / r.len() as f64).sqrt() as f32;
                assert!(db(err / 0.3536) < -100.0, "{from} to {to}, {hz} Hz: {} dB", db(err / 0.3536));
            }
        }
    }

    #[test]
    fn what_does_not_fit_is_removed() {
        let x: Vec<f32> = (0..96000).map(|i| ((i as f64 * 30000.0 / 96000.0).fract() * std::f64::consts::TAU).sin() as f32).collect();
        let y = resample(&x, 0.5);
        assert!(y[2000..46000].iter().all(|v| v.abs() < 1e-4));
    }
}
