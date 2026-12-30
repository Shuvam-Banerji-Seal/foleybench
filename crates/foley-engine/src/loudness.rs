//! Loudness by the EBU R 128 standard, as used by streaming services and TV.

use ebur128::{EbuR128, Mode};

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Loudness {
    /// Whole programme, in LUFS.
    pub integrated: f64,
    /// Loudest three seconds.
    pub short_max: f64,
    /// Loudest 0.4 seconds.
    pub momentary_max: f64,
    /// Difference between quiet and loud parts.
    pub range: f64,
    /// Highest level between samples, in dBTP.
    pub true_peak: f64,
}

/// Levels that services ask for: name, LUFS, highest true peak.
pub const TARGETS: &[(&str, f64, f64)] = &[
    ("YouTube, Spotify, TikTok, Instagram", -14.0, -1.0),
    ("Apple Music, podcasts", -16.0, -1.0),
    ("Mobile and web video", -18.0, -1.0),
    ("Television, Europe and India (EBU R 128)", -23.0, -1.0),
    ("Television, USA (ATSC A/85)", -24.0, -2.0),
];

pub fn measure(l: &[f32], r: &[f32], rate: u32) -> Option<Loudness> {
    let mut m = Live::new(rate)?;
    let mut both = Vec::with_capacity(9600);
    for (a, b) in l.chunks(4800).zip(r.chunks(4800)) {
        both.clear();
        both.extend(a.iter().zip(b).map(|(a, b)| [*a, *b]));
        m.add(&both);
    }
    Some(m.result())
}

/// A running measurement.
pub struct Live {
    m: EbuR128,
    short_max: f64,
    momentary_max: f64,
    pub short: f64,
    pub momentary: f64,
    flat: Vec<f32>,
}

impl Live {
    pub fn new(rate: u32) -> Option<Self> {
        let m = EbuR128::new(2, rate, Mode::I | Mode::S | Mode::M | Mode::LRA | Mode::TRUE_PEAK).ok()?;
        let low = f64::NEG_INFINITY;
        Some(Live { m, short_max: low, momentary_max: low, short: low, momentary: low, flat: vec![] })
    }
    pub fn add(&mut self, frames: &[[f32; 2]]) {
        self.flat.clear();
        self.flat.extend(frames.iter().flatten());
        let _ = self.m.add_frames_f32(&self.flat);
        self.short = self.m.loudness_shortterm().unwrap_or(f64::NEG_INFINITY);
        self.momentary = self.m.loudness_momentary().unwrap_or(f64::NEG_INFINITY);
        self.short_max = self.short_max.max(self.short);
        self.momentary_max = self.momentary_max.max(self.momentary);
    }
    pub fn result(&self) -> Loudness {
        let peak = (0..2).filter_map(|c| self.m.true_peak(c).ok()).fold(0.0, f64::max);
        Loudness {
            integrated: self.m.loudness_global().unwrap_or(f64::NEG_INFINITY),
            short_max: self.short_max,
            momentary_max: self.momentary_max,
            range: self.m.loudness_range().unwrap_or(0.0),
            true_peak: 20.0 * peak.max(1e-9).log10(),
        }
    }
    pub fn reset(&mut self) {
        self.m.reset();
        (self.short_max, self.momentary_max) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    }
}
