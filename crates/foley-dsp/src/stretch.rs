//! Changing length and pitch of a whole recording.

use signalsmith_stretch::Stretch;

/// Changes length by `1 / speed`, and pitch by `semitones`, independently.
/// Works on stereo and returns stereo.
pub fn stretch(l: &[f32], r: &[f32], rate: u32, speed: f64, semitones: f32) -> (Vec<f32>, Vec<f32>) {
    let n = (l.len() as f64 / speed).round().max(1.0) as usize;
    let mut s = Stretch::preset_default(2, rate);
    if semitones != 0.0 {
        s.set_transpose_factor_semitones(semitones, Some(8000.0 / rate as f32));
    }
    // Very short sounds need some silence around them to be analysed.
    let pad = s.input_latency() + s.output_latency();
    let pad_out = (pad as f64 / speed).round() as usize;
    let mut input = vec![0f32; (l.len() + pad * 2) * 2];
    for i in 0..l.len() {
        input[(i + pad) * 2] = l[i];
        input[(i + pad) * 2 + 1] = r[i];
    }
    let mut output = vec![0f32; (n + pad_out * 2) * 2];
    s.exact(&input, &mut output);
    let part = &output[pad_out * 2..][..n * 2];
    (part.iter().step_by(2).copied().collect(), part.iter().skip(1).step_by(2).copied().collect())
}

/// Plays faster or slower like tape: pitch follows speed.
pub fn tape(x: &[f32], speed: f64) -> Vec<f32> {
    crate::resample::resample(x, 1.0 / speed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db, test::*};

    fn freq(x: &[f32]) -> f32 {
        let c: Vec<usize> = x.windows(2).enumerate().filter(|(_, w)| w[0] <= 0.0 && w[1] > 0.0).map(|(i, _)| i).collect();
        (c.len() - 1) as f32 * RATE / (c[c.len() - 1] - c[0]) as f32
    }

    #[test]
    fn length_changes_and_pitch_does_not() {
        let x = sine(440.0, 0.5, 96000);
        for speed in [0.5, 0.8, 1.5, 2.0] {
            let (l, r) = stretch(&x, &x, 48000, speed, 0.0);
            assert_eq!(l.len(), (96000.0 / speed).round() as usize);
            assert_eq!(l.len(), r.len());
            let mid = &l[l.len() / 4..l.len() * 3 / 4];
            assert!((freq(mid) - 440.0).abs() < 3.0, "{speed}: {}", freq(mid));
            assert!(db(rms(mid) / rms(&x)).abs() < 1.0);
        }
        let (l, _) = stretch(&x, &x, 48000, 1.0, 12.0);
        assert!((freq(&l[24000..72000]) - 880.0).abs() < 5.0);
        assert!((freq(&tape(&x, 2.0)[4000..40000]) - 880.0).abs() < 1.0);
    }

    #[test]
    fn a_hit_stays_where_it_should() {
        let mut x = vec![0.0; 48000];
        for (i, v) in x[24000..24400].iter_mut().enumerate() {
            *v = (i as f32 * 0.4).sin() * (-(i as f32) / 60.0).exp();
        }
        for speed in [0.5, 1.6] {
            let (l, _) = stretch(&x, &x, 48000, speed, 0.0);
            let at = (0..l.len()).max_by(|a, b| l[*a].abs().total_cmp(&l[*b].abs())).unwrap() as f64;
            assert!((at - 24000.0 / speed).abs() < 48000.0 * 0.02, "{speed}: {at}");
        }
    }
}
