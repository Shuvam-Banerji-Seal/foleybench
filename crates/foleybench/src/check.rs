//! A second pair of ears: looks over the finished mix and says what a mixing
//! engineer would.

use foley_core::{MASTER, Project, Time, edit::Rack};
use foley_dsp::{
    db,
    filter::{Coef, Kind, Svf},
    gain,
};
use foley_engine::loudness::Loudness;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    Limiter,
    CutLows,
    FadeEnd,
    MonoLows,
}

impl Fix {
    pub fn name(self) -> &'static str {
        match self {
            Fix::Limiter => "Add a limiter",
            Fix::CutLows => "Cut below 32 Hz",
            Fix::FadeEnd => "Fade the end",
            Fix::MonoLows => "Centre the lows",
        }
    }
    pub fn apply(self, p: &mut Project) {
        let master = Rack::Track(MASTER);
        let set = |p: &mut Project, kind: &str, list: &[(&str, f32)], first: bool| {
            let id = p.add_effect(master, kind);
            if let Some(r) = p.rack_mut(master) {
                if let Some(e) = r.iter_mut().find(|e| e.id == id) {
                    e.params = list.iter().map(|(k, v)| (k.to_string(), *v)).collect();
                }
                if first {
                    r.rotate_right(1);
                }
            }
        };
        match self {
            Fix::Limiter => set(p, "limiter", &[("ceiling", -1.0)], false),
            Fix::CutLows => set(p, "filter", &[("type", 1.0), ("cutoff", 32.0), ("slope", 1.0)], true),
            Fix::MonoLows => set(p, "width", &[("mono", 130.0)], true),
            Fix::FadeEnd => {
                let end = p.tracks.iter().map(|t| t.end()).max().unwrap_or_default();
                let last: Vec<_> = p.clips().filter(|(_, c)| c.end() > end - Time::from_ms(60.0)).map(|(_, c)| (c.id, c.len)).collect();
                last.into_iter().for_each(|(id, len)| p.set_fade(id, false, Time::from_secs(0.6).min(len.scale(0.5))));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub text: String,
    pub fix: Option<Fix>,
    /// Will be heard by most people, as opposed to a matter of taste.
    pub serious: bool,
}

fn rms(x: impl Iterator<Item = f32>) -> f32 {
    let (n, s) = x.fold((0usize, 0f64), |(n, s), v| (n + 1, s + v as f64 * v as f64));
    ((s / n.max(1) as f64) as f32).sqrt()
}

fn band(x: &[f32], kind: Kind, hz: f32, rate: f32) -> f32 {
    let c = Coef::new(kind, hz, 0.7, 0.0, rate);
    let mut s = [Svf::default(); 2];
    rms(x.iter().map(|v| {
        let y = s[0].next(&c, *v);
        s[1].next(&c, y)
    }))
}

pub fn look(l: &[f32], r: &[f32], rate: u32, loud: Option<Loudness>) -> Vec<Finding> {
    let mut out = vec![];
    let mut say = |serious, fix, text: String| out.push(Finding { text, fix, serious });
    let Some(m) = loud.filter(|m| m.integrated.is_finite()) else { return out };
    let rate = rate as f32;
    if m.true_peak > 0.0 {
        say(true, Some(Fix::Limiter), format!("The mix goes {:.1} dB over full level and will distort in most formats.", m.true_peak));
    } else if m.true_peak > -0.95 {
        say(
            false,
            Some(Fix::Limiter),
            format!("Peaks reach {:.1} dBTP. MP3 and AAC can push them into distortion; -1 is safe.", m.true_peak),
        );
    }
    if m.integrated < -24.0 {
        say(
            false,
            None,
            format!("The mix is quiet, at {:.0} LUFS. Online video is usually near -14. The export can raise it for you.", m.integrated),
        );
    } else if m.integrated > -10.0 {
        say(
            false,
            None,
            format!("The mix is very loud, at {:.0} LUFS. Platforms will turn it down, and it may tire people.", m.integrated),
        );
    }
    if m.range > 18.0 {
        say(false, None, format!("Quiet and loud parts are {:.0} LU apart. On a phone, the quiet ones may get lost.", m.range));
    }
    let mid: Vec<f32> = l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect();
    let side: Vec<f32> = l.iter().zip(r).map(|(a, b)| (a - b) * 0.5).collect();
    let both = (rms(l.iter().copied()).powi(2) * 0.5 + rms(r.iter().copied()).powi(2) * 0.5).sqrt();
    let lost = db(both / rms(mid.iter().copied()).max(1e-6));
    if lost > 4.0 {
        say(
            true,
            None,
            format!(
                "On one speaker, such as a phone, the mix loses {lost:.0} dB, because left and right cancel. Look for tracks with flipped polarity or extreme width."
            ),
        );
    }
    let (low_mid, low_side) = (band(&mid, Kind::LowPass, 110.0, rate), band(&side, Kind::LowPass, 110.0, rate));
    if db(low_side) > -45.0 && low_side > low_mid * 0.6 {
        say(false, Some(Fix::MonoLows), "Low sounds are spread to the sides, where they lose power. Keep them in the middle.".into());
    }
    let all = rms(mid.iter().copied()).max(1e-6);
    let rumble = band(&mid, Kind::LowPass, 30.0, rate);
    if db(rumble / all) > -11.0 {
        say(
            false,
            Some(Fix::CutLows),
            "Much of the energy lies below 30 Hz. Hardly any speaker plays that, but it eats up headroom.".into(),
        );
    }
    let high = db(band(&mid, Kind::HighPass, 5000.0, rate) / all);
    if high < -42.0 {
        say(
            false,
            None,
            "There is almost nothing above 5 kHz, so the mix may sound dull. A little treble on the brighter sounds helps.".into(),
        );
    } else if high > -7.0 {
        say(false, None, "Most of the energy lies above 5 kHz, which can sound sharp. Check it at low volume.".into());
    }
    let n = l.len();
    let tail = (rate * 0.02) as usize;
    if n > tail * 4 && db(rms(mid[n - tail..].iter().copied())) > -42.0 {
        say(true, Some(Fix::FadeEnd), "The sound stops abruptly at the end.".into());
    }
    let quiet = mid.iter().position(|v| v.abs() > gain(-50.0)).unwrap_or(0) as f32 / rate;
    if quiet > 1.0 {
        say(false, None, format!("The first {quiet:.1} seconds are silent."));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use foley_engine::loudness::measure;

    fn find(l: &[f32], r: &[f32]) -> Vec<Option<Fix>> {
        look(l, r, 48000, measure(l, r, 48000)).into_iter().map(|f| f.fix).collect()
    }
    fn tone(hz: f32, amp: f32) -> Vec<f32> {
        let n = 48000 * 4;
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / 48000.0).sin() * amp * ((n - i) as f32 / 20000.0).min(1.0)).collect()
    }

    #[test]
    fn it_finds_what_is_wrong_and_nothing_else() {
        let mut rng = foley_dsp::Rng::new(1);
        let good: Vec<f32> = tone(200.0, 0.15)
            .iter()
            .zip(tone(1200.0, 0.06))
            .map(|(a, b)| a + b)
            .enumerate()
            .map(|(i, v)| v + rng.both() * 0.01 * ((192000 - i) as f32 / 20000.0).min(1.0))
            .collect();
        assert!(find(&good, &good).is_empty(), "{:?}", look(&good, &good, 48000, measure(&good, &good, 48000)));
        let hot: Vec<f32> = good.iter().map(|v| v * 8.0).collect();
        assert!(find(&hot, &hot).contains(&Some(Fix::Limiter)));
        let flipped: Vec<f32> = good.iter().map(|v| -v * 0.9).collect();
        assert!(look(&good, &flipped, 48000, measure(&good, &flipped, 48000)).iter().any(|f| f.text.contains("one speaker")));
        let deep: Vec<f32> = good.iter().zip(tone(22.0, 0.4)).map(|(a, b)| a + b).collect();
        assert!(find(&deep, &deep).contains(&Some(Fix::CutLows)));
        assert!(find(&good[..100_000], &good[..100_000]).contains(&Some(Fix::FadeEnd)));
    }
}
