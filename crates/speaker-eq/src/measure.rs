//! Hears how a speaker sounds with a microphone, and suggests a curve.
//!
//! A tone rises through all pitches. Comparing what was played with what was
//! heard gives the level at every pitch, with echoes of the room and noise
//! mostly removed.

use crate::model::{Band, RATE, Shape, curve};
use realfft::{RealFftPlanner, num_complex::Complex32};

const LOW: f32 = 30.0;
const HIGH: f32 = 20_000.0;
const SECONDS: f32 = 5.0;
/// Where levels are given: twelve to the octave.
pub const POINTS: usize = 112;

pub fn pitch(i: usize) -> f32 {
    LOW * 2f32.powf(i as f32 / 12.0)
}

/// The rising tone, at a peak level of -12 dB.
pub fn sweep() -> Vec<f32> {
    let n = (SECONDS * RATE) as usize;
    let rise = (HIGH as f64 / LOW as f64).ln();
    let scale = std::f64::consts::TAU * LOW as f64 * SECONDS as f64 / rise;
    (0..n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let fade = (i.min(n - 1 - i) as f32 / 1200.0).min(1.0);
            ((scale * ((t * rise).exp() - 1.0)).sin() as f32) * 0.25 * fade * fade
        })
        .collect()
}

/// How a speaker sounds at one place.
#[derive(Clone, Debug)]
pub struct Heard {
    /// Level at every [`pitch`], in decibels. The middle is around 0.
    pub db: Vec<f32>,
    /// Whether it stood out clearly from the noise.
    pub clear: Vec<bool>,
    /// The microphone's own colour was taken out.
    pub exact: bool,
}

/// Reads a calibration file of a measuring microphone: a pitch and a level in
/// decibels on every line.
pub fn calibration(text: &str) -> Option<Vec<(f32, f32)>> {
    let line = |l: &str| {
        let mut w = l.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|w| !w.is_empty());
        let (hz, db): (f32, f32) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?);
        (hz > 0.0 && db.abs() < 60.0).then_some((hz, db))
    };
    let mut list: Vec<(f32, f32)> = text.lines().filter_map(line).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    (list.len() >= 5).then_some(list)
}

/// Compares a recording with the sweep in it.
pub fn compare(recording: &[f32]) -> Option<Heard> {
    let x = sweep();
    let n = (recording.len() + x.len()).next_power_of_two();
    let mut plan = RealFftPlanner::<f32>::new();
    let (there, back) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
    let spectrum = |s: &[f32]| {
        let mut a = there.make_input_vec();
        a[..s.len()].copy_from_slice(s);
        let mut out = there.make_output_vec();
        let _ = there.process(&mut a, &mut out);
        out
    };
    let (a, mut b) = (spectrum(&x), spectrum(recording));
    // A little is added below, or pitches that were not played would be noise.
    let most = a.iter().map(|c| c.norm_sqr()).fold(0.0, f32::max);
    for (b, a) in b.iter_mut().zip(&a) {
        *b = *b * a.conj() / (a.norm_sqr() + most * 1e-6);
    }
    (b[0].im, b[n / 2].im) = (0.0, 0.0);
    let mut echo = back.make_output_vec();
    back.process(&mut b, &mut echo).ok()?;
    // Now it looks as if a click had been played instead of a tone.
    let hit = (0..recording.len()).max_by(|i, j| echo[*i].abs().total_cmp(&echo[*j].abs()))?;
    let (before, after) = (240, 14_400);
    let cut = |at: usize| {
        let mut part = vec![0.0; 32_768];
        for (i, p) in part.iter_mut().enumerate().take(before + after) {
            let w = if i < before { i as f32 / before as f32 } else { 1.0 - (i - before) as f32 / after as f32 };
            let v = echo.get((at + i + n - before) % n).copied().unwrap_or(0.0);
            *p = v * (0.5 - 0.5 * (w.min(1.0) * std::f32::consts::PI).cos());
        }
        part
    };
    let small = RealFftPlanner::<f32>::new().plan_fft_forward(32_768);
    let levels = |mut part: Vec<f32>| {
        let mut out: Vec<Complex32> = small.make_output_vec();
        let _ = small.process(&mut part, &mut out);
        // A sixth of an octave is averaged, about as finely as ears hear.
        let bin = |hz: f32| hz * 32_768.0 / RATE;
        (0..POINTS)
            .map(|i| {
                let hz = pitch(i);
                let (lo, hi) = (bin(hz * 0.944) as usize, (bin(hz * 1.06).ceil() as usize).min(out.len() - 1));
                let p = &out[lo..=hi.max(lo + 1)];
                10.0 * (p.iter().map(|c| c.norm_sqr()).sum::<f32>() / p.len() as f32).max(1e-20).log10()
            })
            .collect::<Vec<f32>>()
    };
    let level = levels(cut(hit));
    // Before the click there is nothing but noise. Its distance avoids the
    // places where distortion of the speaker shows up.
    let noise = levels(cut((hit + n - 19_200) % n));
    let clear: Vec<bool> = level.iter().zip(&noise).map(|(a, b)| a - b > 10.0).collect();
    let mid: Vec<f32> = (0..POINTS).filter(|i| (300.0..3000.0).contains(&pitch(*i)) && clear[*i]).map(|i| level[i]).collect();
    if mid.len() < 25 {
        return None;
    }
    let zero = mid.iter().sum::<f32>() / mid.len() as f32;
    Some(Heard { db: level.iter().map(|v| v - zero).collect(), clear, exact: false })
}

/// How many places are measured, and seconds to move in between.
pub const PLACES: usize = 3;
const MOVE: f32 = 2.5;

/// What happens right now.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Step {
    /// The tone plays, for the place with this number.
    Tone(usize),
    /// Time to put the microphone somewhere else.
    Move(usize),
}

/// Plays the tone at three places and listens. `level` is 1 for the usual
/// loudness. `tell` hears what happens and how far it is, from 0 to 1, and
/// stops it by returning false.
pub fn listen(speaker: &str, microphone: Option<&str>, level: f32, mut tell: impl FnMut(Step, f32) -> bool) -> Result<Heard, String> {
    let x: Vec<f32> = sweep().iter().map(|v| v * level).collect();
    let mut all = vec![];
    for place in 0..PLACES {
        let mut stopped = false;
        let got = foley_engine::input::play_and_record(Some(speaker), microphone, &x, 0.6, RATE as u32, |d| {
            stopped = !tell(Step::Tone(place), (place as f32 + d * 0.75) / PLACES as f32);
            !stopped
        });
        if stopped {
            return Err("Stopped.".into());
        }
        // A microphone that opens makes a pop. The tone comes later.
        let got = got.map_err(|e| e.to_string())?.split_off(RATE as usize);
        if got.iter().filter(|v| v.abs() > 0.99).count() > 100 {
            return Err("The microphone was too loud and distorted. Turn the microphone or the speaker down a bit.".into());
        }
        all.extend(compare(&got));
        let begun = std::time::Instant::now();
        while place + 1 < PLACES && begun.elapsed().as_secs_f32() < MOVE {
            let d = 0.75 + 0.25 * begun.elapsed().as_secs_f32() / MOVE;
            if !tell(Step::Move(place + 1), (place as f32 + d) / PLACES as f32) {
                return Err("Stopped.".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
    }
    if all.len() < 2 {
        return Err("The tone was hardly heard. Turn the speaker up, bring the microphone closer, or find a quieter moment.".into());
    }
    average(&all).ok_or_else(|| "Nothing was heard.".into())
}

/// Several places together. Averaging power and not decibels keeps a hole at
/// one of them from counting too much.
pub fn average(all: &[Heard]) -> Option<Heard> {
    let n = all.len();
    let db = |i: usize| 10.0 * (all.iter().map(|h| 10f32.powf(h.db[i] / 10.0)).sum::<f32>() / n as f32).log10();
    (n > 0).then(|| Heard {
        db: (0..POINTS).map(db).collect(),
        clear: (0..POINTS).map(|i| all.iter().filter(|h| h.clear[i]).count() * 2 > n).collect(),
        exact: false,
    })
}

/// A speaker in a room should fall gently towards the highs. One that measures
/// flat there sounds sharp.
fn goal(hz: f32) -> f32 {
    -0.8 * (hz / 1000.0).log2()
}

impl Heard {
    /// Takes out what the microphone adds.
    pub fn correct(&mut self, list: &[(f32, f32)]) {
        for (i, v) in self.db.iter_mut().enumerate() {
            let hz = pitch(i);
            let k = list.partition_point(|p| p.0 < hz);
            *v -= match (k.checked_sub(1).and_then(|k| list.get(k)), list.get(k)) {
                (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((hz / a.0).ln() / (b.0 / a.0).ln()),
                (Some(a), None) => a.1,
                (None, Some(b)) => b.1,
                (None, None) => 0.0,
            };
        }
        self.exact = true;
    }

    /// Averages a third of an octave, because narrow dips change with every
    /// move of the head and should be left alone.
    fn smooth(&self) -> Vec<f32> {
        (0..POINTS)
            .map(|i| {
                let k = 3.min(i).min(POINTS - 1 - i);
                let part = &self.db[i - k..=i + k];
                part.iter().sum::<f32>() / part.len() as f32
            })
            .collect()
    }

    /// The lowest and highest pitch the speaker plays properly. Holes between
    /// them do not matter, only where it falls off for good.
    pub fn range(&self) -> (f32, f32) {
        let wide = |i: usize| {
            let (a, b) = (i.saturating_sub(4), (i + 5).min(POINTS));
            let level = (a..b).map(|k| self.db[k] - goal(pitch(k))).sum::<f32>() / (b - a) as f32;
            let clear = (a..b).filter(|k| self.clear[*k]).count() * 3 >= (b - a) * 2;
            clear && level > -9.0
        };
        let low = (0..POINTS).find(|i| (*i..*i + 6).all(|k| wide(k.min(POINTS - 1)))).unwrap_or(0);
        let high = (0..POINTS).rev().find(|i| wide(*i)).unwrap_or(POINTS - 1);
        (pitch(low), pitch(high.max(low)))
    }

    /// What has to change at every pitch. Holes are not filled up all the way,
    /// because that strains a speaker and helps little.
    fn change(&self) -> Vec<f32> {
        let (low, high) = self.range();
        let s = self.smooth();
        (0..POINTS)
            .map(|i| {
                let hz = pitch(i);
                // Fades out within half an octave of the ends of the range.
                let inside = ((hz / low).log2() * 2.0).min((high / hz).log2() * 2.0).clamp(0.0, 1.0);
                // Small microphones have a resonance around 10 kHz, which must not
                // be taken for the speaker's.
                let sure = if self.exact { 1.0 } else { 1.0 - 0.65 * (hz / 5000.0).log2().clamp(0.0, 1.0) };
                ((goal(hz) - s[i]) * 0.85 * sure).clamp(-9.0, 4.5) * inside
            })
            .collect()
    }

    /// A few points that come closest to what has to change.
    pub fn suggest(&self) -> Vec<Band> {
        let want = self.change();
        let (low, high) = self.range();
        let grid: Vec<f32> = (0..POINTS).map(pitch).collect();
        let miss = |bands: &[Band]| -> f32 {
            let c: Vec<_> = bands.iter().map(|b| b.coef()).collect();
            let off = |i: usize| want[i] - c.iter().map(|c| foley_dsp::db(c.level(grid[i], RATE))).sum::<f32>();
            (0..POINTS).map(|i| off(i) * off(i)).sum::<f32>() / POINTS as f32
        };
        let mut bands: Vec<Band> = vec![];
        let mut now = miss(&bands);
        while bands.len() < 8 && now > 0.12 {
            // The best single point to add, from a coarse choice.
            let mut best: Option<(f32, Band)> = None;
            for i in (0..POINTS).step_by(3).filter(|i| (low..=high).contains(&grid[*i])) {
                let left = want[i] - curve(&bands, grid[i]);
                if left.abs() < 0.4 {
                    continue;
                }
                for q in [0.6, 1.0, 1.7, 3.0] {
                    let b = Band::new(Shape::Bell, grid[i], left.clamp(-9.0, 5.0), q);
                    bands.push(b);
                    let m = miss(&bands);
                    bands.pop();
                    if best.is_none_or(|x| m < x.0) {
                        best = Some((m, b));
                    }
                }
            }
            let Some((_, b)) = best else { break };
            bands.push(b);
            // Then all of them move a bit until nothing gets better.
            let mut step = 1.0f32;
            let mut m = miss(&bands);
            for _ in 0..40 {
                let was = m;
                for i in 0..bands.len() {
                    for k in 0..6 {
                        let old = bands[i];
                        let b = &mut bands[i];
                        match k {
                            0 => b.hz = (b.hz * (0.12 * step).exp2()).min(high),
                            1 => b.hz = (b.hz * (-0.12 * step).exp2()).max(low),
                            2 => b.db = (b.db + 0.5 * step).min(5.0),
                            3 => b.db = (b.db - 0.5 * step).max(-10.0),
                            4 => b.q = (b.q * (0.2 * step).exp2()).min(4.0),
                            _ => b.q = (b.q * (-0.2 * step).exp2()).max(0.5),
                        }
                        let t = miss(&bands);
                        if t < m { m = t } else { bands[i] = old }
                    }
                }
                if was - m < 1e-4 {
                    if step < 0.2 {
                        break;
                    }
                    step *= 0.5;
                }
            }
            if now - m < 0.03 {
                bands.pop();
                break;
            }
            now = m;
        }
        bands.retain(|b| b.db.abs() >= 0.3);
        for b in &mut bands {
            (b.hz, b.db, b.q) = (b.hz.round(), (b.db * 10.0).round() / 10.0, (b.q * 100.0).round() / 100.0);
        }
        bands.sort_by(|a, b| a.hz.total_cmp(&b.hz));
        bands
    }

    /// How uneven it is within its range, in decibels, after adding a curve.
    pub fn uneven(&self, bands: &[Band]) -> f32 {
        let (low, high) = self.range();
        let s = self.smooth();
        let v: Vec<f32> =
            (0..POINTS).filter(|i| (low..=high).contains(&pitch(*i))).map(|i| s[i] + curve(bands, pitch(i)) - goal(pitch(i))).collect();
        let mid = v.iter().sum::<f32>() / v.len().max(1) as f32;
        (v.iter().map(|x| (x - mid) * (x - mid)).sum::<f32>() / v.len().max(1) as f32).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chain::{Chain, Plan},
        model::Speaker,
    };

    /// A pretend speaker: some points, a delay, a wall, and noise.
    fn record(bands: Vec<Band>, wall: f32, noise: f32) -> Vec<f32> {
        let s = Speaker { on: true, bands, room: false, ..Default::default() };
        let mut l = vec![0.0; 58_000];
        l.extend(sweep());
        l.extend(vec![0.0; 24_000]);
        let mut r = l.clone();
        Chain::new(&Plan::new(&s, 0.0)).run(&mut l, &mut r);
        let mut rng = foley_dsp::Rng::new(5);
        (0..l.len()).map(|i| 0.2 * l[i] + wall * if i > 900 { l[i - 900] } else { 0.0 } + rng.both() * noise).collect()
    }
    fn speaker() -> Vec<Band> {
        vec![
            Band::new(Shape::LowCut, 120.0, 0.0, 0.7),
            Band::new(Shape::Bell, 400.0, 6.0, 1.2),
            Band::new(Shape::Bell, 2500.0, -5.0, 1.5),
            Band::new(Shape::Bell, 7000.0, 5.0, 2.0),
        ]
    }

    #[test]
    fn a_speaker_is_heard_as_it_is() {
        let h = compare(&record(speaker(), 0.0, 0.0005)).unwrap();
        let want: Vec<f32> = (0..POINTS).map(|i| curve(&speaker(), pitch(i))).collect();
        let mid: Vec<f32> = (0..POINTS).filter(|i| (300.0..3000.0).contains(&pitch(*i))).map(|i| want[i]).collect();
        let zero = mid.iter().sum::<f32>() / mid.len() as f32;
        for i in (0..POINTS).filter(|i| (60.0..15_000.0).contains(&pitch(*i))) {
            assert!((h.db[i] - want[i] + zero).abs() < 1.6, "{} Hz: {} instead of {}", pitch(i), h.db[i], want[i] - zero);
            assert!(h.clear[i]);
        }
    }

    #[test]
    fn the_suggestion_makes_it_more_even() {
        let h = compare(&record(speaker(), 0.04, 0.0005)).unwrap();
        let b = h.suggest();
        let (before, after) = (h.uneven(&[]), h.uneven(&b));
        assert!(before > 2.0 && after < before * 0.55, "{before} dB became {after} dB with {b:?}");
        // Lows the speaker cannot play are not forced.
        assert!(curve(&b, 45.0) < 1.5, "{}", curve(&b, 45.0));
        assert!(b.len() <= 8 && b.iter().all(|b| b.db <= 5.0));
    }

    #[test]
    fn a_hole_in_the_middle_does_not_end_the_range() {
        let mut h = Heard { db: (0..POINTS).map(|i| goal(pitch(i))).collect(), clear: vec![true; POINTS], exact: false };
        for (i, v) in h.db.iter_mut().enumerate() {
            let hz = pitch(i);
            *v -= if (900.0..1150.0).contains(&hz) {
                14.0
            } else if hz < 80.0 {
                25.0
            } else {
                0.0
            };
        }
        let (low, high) = h.range();
        assert!((70.0..110.0).contains(&low) && high > 15_000.0, "{low} to {high}");
        // Holes are filled up a little at most.
        assert!(h.suggest().iter().all(|b| b.db <= 5.0));
    }

    #[test]
    fn a_calibrated_microphone_is_believed() {
        let list = calibration("\"Sens Factor =-1.5dB\"\n* comment\n20 -1.0\n100,0.0\n1000 0.0\n10000\t6.0\n20000 6.0").unwrap();
        assert_eq!(list.len(), 5);
        let mut h = Heard { db: (0..POINTS).map(|i| goal(pitch(i))).collect(), clear: vec![true; POINTS], exact: false };
        for (i, v) in h.db.iter_mut().enumerate() {
            *v += 6.0 * ((pitch(i) / 1000.0).ln() / 10f32.ln()).clamp(0.0, 1.0);
        }
        assert!(!h.suggest().is_empty());
        h.correct(&list);
        assert!(h.uneven(&[]) < 0.2 && h.suggest().is_empty(), "{:?}", h.suggest());
        assert!(calibration("hello\n1 2").is_none());
    }

    #[test]
    fn noise_alone_gives_no_answer() {
        let mut rng = foley_dsp::Rng::new(9);
        let x: Vec<f32> = (0..320_000).map(|_| rng.both() * 0.05).collect();
        assert!(compare(&x).is_none());
    }

    #[test]
    fn a_good_speaker_is_left_alone() {
        // Falls by 0.8 dB per octave already.
        let h = Heard { db: (0..POINTS).map(|i| goal(pitch(i))).collect(), clear: vec![true; POINTS], exact: false };
        assert!(h.suggest().is_empty());
        assert!(h.uneven(&[]) < 0.01);
    }
}
