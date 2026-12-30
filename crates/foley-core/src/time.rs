//! Exact time.
//!
//! A [`Time`] counts "flicks": 1/705,600,000 of a second. That number divides
//! evenly by every common sample rate and frame rate, 23.976 and 29.97
//! included, so a position never drifts when it moves between frames and
//! samples.

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

/// Flicks in one second.
pub const FLICKS: i64 = 705_600_000;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Time(pub i64);

impl Time {
    pub const ZERO: Time = Time(0);
    pub const MAX: Time = Time(i64::MAX / 4);

    pub fn from_secs(secs: f64) -> Self {
        Time((secs * FLICKS as f64).round() as i64)
    }
    pub fn from_ms(ms: f64) -> Self {
        Self::from_secs(ms / 1000.0)
    }
    pub fn secs(self) -> f64 {
        self.0 as f64 / FLICKS as f64
    }
    pub fn from_samples(samples: i64, rate: u32) -> Self {
        Time((samples as i128 * FLICKS as i128 / rate as i128) as i64)
    }
    /// The nearest sample.
    pub fn samples(self, rate: u32) -> i64 {
        let n = self.0 as i128 * rate as i128;
        (n + FLICKS as i128 / 2).div_euclid(FLICKS as i128) as i64
    }
    pub fn abs(self) -> Self {
        Time(self.0.abs())
    }
    /// This time multiplied by a factor, to the nearest flick.
    pub fn scale(self, factor: f64) -> Self {
        Time((self.0 as f64 * factor).round() as i64)
    }
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }
}

impl Add for Time {
    type Output = Time;
    fn add(self, o: Time) -> Time {
        Time(self.0 + o.0)
    }
}
impl Sub for Time {
    type Output = Time;
    fn sub(self, o: Time) -> Time {
        Time(self.0 - o.0)
    }
}
impl Neg for Time {
    type Output = Time;
    fn neg(self) -> Time {
        Time(-self.0)
    }
}
impl AddAssign for Time {
    fn add_assign(&mut self, o: Time) {
        self.0 += o.0;
    }
}
impl SubAssign for Time {
    fn sub_assign(&mut self, o: Time) {
        self.0 -= o.0;
    }
}

/// Frames per second as a fraction, so 29.97 is exactly 30000/1001.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
    /// Drop-frame timecode. Only meaningful at 29.97 and 59.94.
    #[serde(default)]
    pub drop: bool,
}

impl Default for FrameRate {
    fn default() -> Self {
        FrameRate::whole(30)
    }
}

impl FrameRate {
    pub const COMMON: [FrameRate; 10] = [
        FrameRate { num: 24000, den: 1001, drop: false },
        FrameRate { num: 24, den: 1, drop: false },
        FrameRate { num: 25, den: 1, drop: false },
        FrameRate { num: 30000, den: 1001, drop: false },
        FrameRate { num: 30000, den: 1001, drop: true },
        FrameRate { num: 30, den: 1, drop: false },
        FrameRate { num: 50, den: 1, drop: false },
        FrameRate { num: 60000, den: 1001, drop: true },
        FrameRate { num: 60, den: 1, drop: false },
        FrameRate { num: 120, den: 1, drop: false },
    ];

    pub const fn whole(fps: u32) -> Self {
        FrameRate { num: fps, den: 1, drop: false }
    }
    /// The nearest rate we know for a measured number, else a whole fraction.
    pub fn from_f64(fps: f64) -> Self {
        for r in [Self::COMMON[0], Self::COMMON[3], FrameRate { num: 60000, den: 1001, drop: false }] {
            if (r.fps() - fps).abs() < 0.004 {
                return r;
            }
        }
        if (fps - fps.round()).abs() < 0.001 {
            return Self::whole(fps.round().max(1.0) as u32);
        }
        FrameRate { num: (fps * 1000.0).round().max(1.0) as u32, den: 1000, drop: false }
    }
    pub fn fps(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    pub fn frame(self) -> Time {
        self.at(1)
    }
    /// The start of a frame.
    pub fn at(self, frame: i64) -> Time {
        let n = frame as i128 * self.den as i128 * FLICKS as i128;
        Time((n + self.num as i128 / 2).div_euclid(self.num as i128) as i64)
    }
    /// The frame that is on screen at this time.
    pub fn frame_at(self, t: Time) -> i64 {
        let guess = (t.0 as i128 * self.num as i128).div_euclid(self.den as i128 * FLICKS as i128) as i64;
        // Rates that do not divide evenly round frame starts, so check both sides.
        if self.at(guess + 1) <= t {
            guess + 1
        } else if self.at(guess) > t {
            guess - 1
        } else {
            guess
        }
    }
    /// The start of the nearest frame.
    pub fn round(self, t: Time) -> Time {
        let f = self.frame_at(t);
        let (a, b) = (self.at(f), self.at(f + 1));
        if t - a <= b - t { a } else { b }
    }
    pub fn label(self) -> String {
        let f = self.fps();
        let n = if (f - f.round()).abs() < 1e-6 { format!("{}", f.round()) } else { format!("{f:.3}").trim_end_matches('0').to_string() };
        if self.drop { format!("{n} DF") } else { n }
    }
    /// `HH:MM:SS:FF`, with `;` before the frames when drop-frame.
    pub fn timecode(self, t: Time) -> String {
        let base = self.fps().round().max(1.0) as i64;
        let mut f = self.frame_at(Time(t.0.abs()));
        if self.drop && self.den == 1001 {
            // Frame numbers 0 and 1 are skipped each minute, except every tenth.
            let skip = base / 15;
            let per_min = base * 60 - skip;
            let per_ten = per_min * 10 + skip;
            let (tens, rest) = (f / per_ten, f % per_ten);
            f += skip * 9 * tens + if rest >= base * 60 { skip * (1 + (rest - base * 60) / per_min) } else { 0 };
        }
        let sep = if self.drop { ';' } else { ':' };
        let sign = if t.0 < 0 { "-" } else { "" };
        format!("{sign}{:02}:{:02}:{:02}{sep}{:02}", f / base / 3600, f / base / 60 % 60, f / base % 60, f % base)
    }
    /// Reads timecode, or `+12` frames, or `3.5s`, or a plain frame count.
    pub fn parse(self, text: &str) -> Option<Time> {
        let s = text.trim();
        let (neg, s) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s.strip_prefix('+').unwrap_or(s)),
        };
        let t = if let Some(v) = s.strip_suffix("ms") {
            Time::from_ms(v.trim().parse().ok()?)
        } else if let Some(v) = s.strip_suffix('s') {
            Time::from_secs(v.trim().parse().ok()?)
        } else if s.contains([':', ';']) {
            let parts: Vec<i64> = s.split([':', ';']).map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
            if parts.len() > 4 || parts.iter().any(|p| *p < 0) {
                return None;
            }
            let base = self.fps().round().max(1.0) as i64;
            let mut v = [0i64; 4];
            v[4 - parts.len()..].copy_from_slice(&parts);
            let mut f = ((v[0] * 60 + v[1]) * 60 + v[2]) * base + v[3];
            if self.drop && self.den == 1001 {
                let mins = v[0] * 60 + v[1];
                f -= base / 15 * (mins - mins / 10);
            }
            self.at(f)
        } else {
            self.at(s.parse().ok()?)
        };
        Some(if neg { -t } else { t })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_common_rate_divides_evenly() {
        for rate in [8000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000] {
            assert_eq!(FLICKS % rate, 0, "{rate}");
        }
        for r in FrameRate::COMMON {
            assert_eq!(FLICKS * r.den as i64 % r.num as i64, 0, "{}", r.label());
        }
    }

    #[test]
    fn samples_and_frames_round_trip() {
        for rate in [44100, 48000, 96000] {
            for n in [0, 1, 7, 44099, 123_456_789, -5] {
                assert_eq!(Time::from_samples(n, rate).samples(rate), n);
            }
        }
        for r in FrameRate::COMMON.into_iter().chain([FrameRate { num: 12345, den: 1000, drop: false }]) {
            for f in [0, 1, 2, 999, 107_892, 1_000_003] {
                assert_eq!(r.frame_at(r.at(f)), f, "{}", r.label());
                assert_eq!(r.round(r.at(f) + Time(9)), r.at(f));
            }
        }
    }

    #[test]
    fn an_hour_of_drop_frame_reads_as_an_hour() {
        let r = FrameRate { num: 30000, den: 1001, drop: true };
        assert_eq!(r.timecode(r.at(107_892)), "01:00:00;00");
        assert_eq!(r.timecode(r.at(1799)), "00:00:59;29");
        assert_eq!(r.timecode(r.at(1800)), "00:01:00;02");
        assert_eq!(r.timecode(r.at(17_982)), "00:10:00;00");
    }

    #[test]
    fn timecode_can_be_read_back() {
        for r in FrameRate::COMMON {
            for f in [0, 29, 1800, 17_982, 107_892, 200_001] {
                assert_eq!(r.parse(&r.timecode(r.at(f))), Some(r.at(f)), "{} frame {f}", r.label());
            }
        }
        let r = FrameRate::whole(25);
        assert_eq!(r.parse("2s"), Some(Time::from_secs(2.0)));
        assert_eq!(r.parse("-40ms"), Some(Time::from_ms(-40.0)));
        assert_eq!(r.parse("12"), Some(r.at(12)));
        assert_eq!(r.parse("nonsense"), None);
    }

    #[test]
    fn measured_rates_are_recognised() {
        assert_eq!(FrameRate::from_f64(23.976), FrameRate::COMMON[0]);
        assert_eq!(FrameRate::from_f64(29.97003), FrameRate::COMMON[3]);
        assert_eq!(FrameRate::from_f64(25.0), FrameRate::whole(25));
    }
}
