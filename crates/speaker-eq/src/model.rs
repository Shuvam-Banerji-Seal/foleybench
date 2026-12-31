//! What can be set for a speaker, and how it is kept.

use foley_dsp::{
    db,
    filter::{Coef, Kind},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

pub const RATE: f32 = 48_000.0;
/// The most points an equaliser can have.
pub const MOST: usize = 20;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Bell,
    LowShelf,
    HighShelf,
    LowCut,
    HighCut,
    Notch,
}

impl Shape {
    pub const ALL: [(Shape, &str); 6] = [
        (Shape::Bell, "Bell"),
        (Shape::LowShelf, "Low shelf"),
        (Shape::HighShelf, "High shelf"),
        (Shape::LowCut, "Low cut"),
        (Shape::HighCut, "High cut"),
        (Shape::Notch, "Notch"),
    ];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|s| s.0 == self).map_or("", |s| s.1)
    }
    pub fn kind(self) -> Kind {
        match self {
            Shape::Bell => Kind::Bell,
            Shape::LowShelf => Kind::LowShelf,
            Shape::HighShelf => Kind::HighShelf,
            Shape::LowCut => Kind::HighPass,
            Shape::HighCut => Kind::LowPass,
            Shape::Notch => Kind::Notch,
        }
    }
    /// Cuts and notches have no gain to set.
    pub fn has_gain(self) -> bool {
        matches!(self, Shape::Bell | Shape::LowShelf | Shape::HighShelf)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub on: bool,
    pub shape: Shape,
    pub hz: f32,
    pub db: f32,
    pub q: f32,
}

impl Band {
    pub fn new(shape: Shape, hz: f32, db: f32, q: f32) -> Self {
        Band { on: true, shape, hz, db, q }
    }
    pub fn coef(&self) -> Coef {
        Coef::new(self.shape.kind(), self.hz, self.q, self.db, RATE)
    }
}

/// The octaves of a usual equaliser.
pub const OCTAVES: [f32; 10] = [31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];

pub fn sliders(gains: [f32; 10]) -> Vec<Band> {
    OCTAVES.iter().zip(gains).map(|(hz, db)| Band::new(Shape::Bell, *hz, db, 1.4)).collect()
}

/// Settings of one speaker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speaker {
    /// As the system calls it, for when it is not connected.
    pub name: String,
    pub on: bool,
    pub bands: Vec<Band>,
    /// Louder or quieter as a whole.
    pub level: f32,
    /// Turns everything down as far as the strongest boost goes up.
    pub room: bool,
    /// From -1 (left) to 1 (right).
    pub balance: f32,
    pub mono: bool,
    /// Evens out loud and quiet.
    pub night: bool,
    /// Brings everything to the same loudness, whatever plays it.
    pub same: bool,
    /// Fuller sound at low volume, from 0 to 1.
    pub loudness: f32,
    /// Lets small speakers suggest lows they cannot play, from 0 to 1.
    pub deep: f32,
    /// How far apart the sides are. 1 is as recorded.
    pub width: f32,
    /// Lets each ear hear some of the other side, as with speakers. 0 to 1.
    pub blend: f32,
    /// For comparing: the sound without the equaliser, but just as loud as with
    /// it. Like the next one, it is never kept in the file, and ends when the
    /// window or command that asked for it is gone.
    pub plain: bool,
    /// For measuring: the sound untouched, for a moment.
    pub skip: bool,
    /// Which preset this came from, until something is changed.
    pub preset: Option<String>,
}

impl Default for Speaker {
    fn default() -> Self {
        Speaker {
            name: String::new(),
            on: false,
            bands: sliders([0.0; 10]),
            level: 0.0,
            room: true,
            balance: 0.0,
            mono: false,
            night: false,
            same: false,
            loudness: 0.0,
            deep: 0.0,
            width: 1.0,
            blend: 0.0,
            plain: false,
            skip: false,
            preset: Some("Flat".into()),
        }
    }
}

/// What a set of bands does to a frequency, in decibels.
pub fn curve(bands: &[Band], hz: f32) -> f32 {
    bands.iter().filter(|b| b.on).map(|b| db(b.coef().level(hz, RATE))).sum()
}

impl Speaker {
    /// The same settings with everything in its proper range. A file can be
    /// damaged or edited by hand, and nothing in it may reach a speaker as
    /// noise.
    pub fn sane(&self) -> Speaker {
        let fit = |v: f32, low: f32, high: f32, rest: f32| if v.is_finite() { v.clamp(low, high) } else { rest };
        let whole = |b: &&Band| b.hz.is_finite() && b.hz > 0.0 && b.db.is_finite() && b.q.is_finite() && b.q > 0.0;
        let band = |b: &Band| Band { hz: b.hz.clamp(10.0, 22_000.0), db: b.db.clamp(-30.0, 30.0), q: b.q.clamp(0.1, 30.0), ..*b };
        Speaker {
            bands: self.bands.iter().filter(whole).take(MOST).map(band).collect(),
            level: fit(self.level, -40.0, 24.0, 0.0),
            balance: fit(self.balance, -1.0, 1.0, 0.0),
            loudness: fit(self.loudness, 0.0, 1.0, 0.0),
            deep: fit(self.deep, 0.0, 1.0, 0.0),
            width: fit(self.width, 0.0, 2.0, 1.0),
            blend: fit(self.blend, 0.0, 1.0, 0.0),
            ..self.clone()
        }
    }

    /// What ears miss at low volume: a lift of the lows, and a small one of the
    /// highs. `volume` is that of the speaker, in decibels.
    ///
    /// Fitted to ISO 226, which says how loud a tone has to be to sound as loud
    /// as another. It stays within 0.7 dB of it down to 20 dB below full
    /// volume, from 30 Hz to 12.5 kHz.
    pub fn quiet(&self, volume: f32) -> [Band; 2] {
        let a = (-volume).clamp(0.0, 30.0);
        let (low, high) = (0.535 * a - 0.0006 * a * a, 0.142 * a);
        let band = |shape, hz, db: f32, q| Band { on: self.loudness > 0.0, ..Band::new(shape, hz, db * self.loudness, q) };
        [band(Shape::LowShelf, 130.0, low, 0.414), band(Shape::HighShelf, 9840.0, high, 1.2)]
    }

    /// How far everything is turned down to make room for boosts.
    pub fn headroom(&self, volume: f32) -> f32 {
        if !self.room {
            return 0.0;
        }
        let steps = 240;
        let c: Vec<Coef> = self.bands.iter().chain(&self.quiet(volume)).filter(|b| b.on).map(|b| b.coef()).collect();
        let level = |hz: f32| c.iter().map(|c| db(c.level(hz, RATE))).sum::<f32>();
        (0..=steps).map(|i| level(20.0 * 1000f32.powf(i as f32 / steps as f32))).fold(0.0, f32::max)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub speakers: BTreeMap<String, Speaker>,
    pub presets: BTreeMap<String, Vec<Band>>,
}

fn file() -> PathBuf {
    let dir = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    dir.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")).join("speaker-eq/settings.json")
}

impl Settings {
    /// Reads the settings. A damaged file is put aside, not overwritten.
    pub fn load() -> Self {
        let f = file();
        let Ok(text) = std::fs::read_to_string(&f) else { return Self::default() };
        let mut all: Self = serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("speaker-eq: the settings could not be read ({e}). They are kept as settings.json.broken.");
            let _ = std::fs::rename(&f, f.with_extension("json.broken"));
            Self::default()
        });
        all.speakers.values_mut().for_each(|s| *s = s.sane());
        all
    }
    pub fn save(&self) -> std::io::Result<()> {
        let f = file();
        let part = f.with_extension("part");
        std::fs::create_dir_all(f.parent().unwrap_or(&f))?;
        let mut kept = self.clone();
        kept.speakers.values_mut().for_each(|s| (s.plain, s.skip) = (false, false));
        std::fs::write(&part, serde_json::to_string_pretty(&kept)?)?;
        std::fs::rename(part, f)
    }
}

/// Presets that come along: name, what for, and ten octaves.
pub const READY: [(&str, &str, [f32; 10]); 9] = [
    ("Flat", "Nothing changed", [0.0; 10]),
    ("Bass up", "More weight, without mud", [6.0, 5.5, 4.0, 1.0, -0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble up", "More air and detail", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 4.5]),
    ("Clear voices", "Films, calls and podcasts", [-6.0, -4.0, -2.0, -1.0, 0.5, 2.0, 3.5, 3.0, 0.5, -1.0]),
    ("Small speakers", "Lets go of lows they cannot play, and fills in above", [-12.0, -8.0, 1.0, 3.0, 1.0, 0.0, 0.0, 1.0, 2.0, 1.5]),
    ("Boomy room", "Takes the hum out of lows near a wall", [-1.0, -3.0, -4.5, -3.0, -1.0, 0.0, 0.0, 0.5, 0.5, 0.0]),
    ("Music", "A gentle lift at both ends", [3.5, 3.0, 1.5, 0.0, -1.0, -0.5, 0.5, 1.5, 2.5, 3.0]),
    ("Soft", "Easy on the ears for long listening", [1.0, 1.0, 0.5, 0.0, 0.0, -0.5, -2.0, -3.0, -3.5, -4.0]),
    ("Quiet evening", "Fuller at low volume", [7.0, 5.0, 2.5, 0.5, 0.0, 0.0, 0.0, 1.0, 2.5, 3.5]),
];

/// The points as a file for Equalizer APO, which many other apps read too.
pub fn write_apo(s: &Speaker) -> String {
    let own = Speaker { loudness: 0.0, room: true, ..s.clone() };
    let mut out = format!("Preamp: {:.1} dB\n", s.level - own.headroom(0.0));
    for (i, b) in s.bands.iter().enumerate() {
        let kind = match b.shape {
            Shape::Bell => "PK",
            Shape::LowShelf => "LSC",
            Shape::HighShelf => "HSC",
            Shape::LowCut => "HPQ",
            Shape::HighCut => "LPQ",
            Shape::Notch => "NO",
        };
        let gain = if b.shape.has_gain() { format!(" Gain {:.1} dB", b.db) } else { String::new() };
        out += &format!("Filter {}: {} {kind} Fc {:.0} Hz{gain} Q {:.2}\n", i + 1, if b.on { "ON" } else { "OFF" }, b.hz, b.q);
    }
    out
}

/// Reads the text format of Equalizer APO, which AutoEq and many forums use.
/// Returns the level and the bands.
pub fn parse_apo(text: &str) -> Option<(f32, Vec<Band>)> {
    let mut level = 0.0;
    let mut bands = vec![];
    for line in text.lines() {
        let Some((head, rest)) = line.split_once(':') else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let after = |key: &str| -> Option<f32> {
            let i = words.iter().position(|w| w.eq_ignore_ascii_case(key))?;
            words.get(i + 1)?.parse().ok().filter(|v: &f32| v.is_finite())
        };
        let head = head.trim().to_ascii_lowercase();
        if head == "preamp" {
            level = words.first().and_then(|w| w.parse().ok()).filter(|v: &f32| v.is_finite()).unwrap_or(0.0);
        } else if head.starts_with("filter") {
            let shape = words.iter().find_map(|w| match w.to_ascii_uppercase().as_str() {
                "PK" | "PEQ" | "MODAL" => Some(Shape::Bell),
                "LS" | "LSC" | "LSQ" => Some(Shape::LowShelf),
                "HS" | "HSC" | "HSQ" => Some(Shape::HighShelf),
                "HP" | "HPQ" => Some(Shape::LowCut),
                "LP" | "LPQ" => Some(Shape::HighCut),
                "NO" => Some(Shape::Notch),
                _ => None,
            });
            let (Some(shape), Some(hz)) = (shape, after("Fc")) else { continue };
            bands.push(Band {
                on: words.first().is_none_or(|w| !w.eq_ignore_ascii_case("off")),
                shape,
                hz: hz.clamp(10.0, 22_000.0),
                db: after("Gain").unwrap_or(0.0).clamp(-30.0, 30.0),
                q: after("Q").unwrap_or(std::f32::consts::FRAC_1_SQRT_2).clamp(0.1, 30.0),
            });
        }
    }
    bands.truncate(MOST);
    (!bands.is_empty()).then_some((level, bands))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boost_makes_room_for_itself() {
        let mut s = Speaker { bands: vec![Band::new(Shape::Bell, 100.0, 6.0, 1.0)], ..Speaker::default() };
        assert!((s.headroom(0.0) - 6.0).abs() < 0.05, "{}", s.headroom(0.0));
        s.bands[0].db = -6.0;
        assert!(s.headroom(0.0) < 0.01);
        s.room = false;
        assert_eq!(s.headroom(0.0), 0.0);
        for (name, _, g) in READY {
            let s = Speaker { bands: sliders(g), ..Speaker::default() };
            assert!((0.0..12.0).contains(&s.headroom(0.0)), "{name}: {}", s.headroom(0.0));
        }
    }

    /// Values of ISO 226:2003 for 80 and 60 phon, by its own formula.
    #[test]
    fn low_volume_is_made_up_for_as_ears_need_it() {
        let s = Speaker { loudness: 1.0, ..Speaker::default() };
        let b = s.quiet(-20.0);
        for (hz, want) in
            [(31.5, 9.4), (63.0, 7.6), (100.0, 6.2), (200.0, 3.9), (500.0, 1.2), (1000.0, 0.0), (8000.0, 0.3), (12_500.0, 3.2)]
        {
            let got = curve(&b, hz);
            assert!((got - want).abs() < 0.8, "{hz} Hz: {got} instead of {want}");
        }
        assert_eq!(curve(&s.quiet(3.0), 50.0), 0.0);
        assert!(curve(&Speaker::default().quiet(-20.0), 50.0) == 0.0);
    }

    #[test]
    fn equalizer_apo_files_are_read() {
        let text = "Preamp: -6.2 dB\r\nFilter 1: ON PK Fc 105 Hz Gain 5.5 dB Q 0.70\nFilter 2: ON LSC Fc 105 Hz Gain -2 dB Q 0.7\nFilter 3: OFF HP Fc 20 Hz\nnonsense\nFilter 4: ON PK Fc x Hz";
        let (level, b) = parse_apo(text).unwrap();
        assert_eq!(level, -6.2);
        assert_eq!(b.len(), 3);
        assert_eq!(b[0], Band::new(Shape::Bell, 105.0, 5.5, 0.7));
        assert_eq!((b[1].shape, b[1].db), (Shape::LowShelf, -2.0));
        assert_eq!((b[2].on, b[2].shape), (false, Shape::LowCut));
        assert!(parse_apo("hello").is_none());
    }

    #[test]
    fn a_saved_file_reads_the_same_again() {
        let mut bands: Vec<Band> = Shape::ALL.iter().enumerate().map(|(i, s)| Band::new(s.0, 100.0 * (i + 1) as f32, 0.0, 0.7)).collect();
        (bands[0].db, bands[1].db, bands[2].db, bands[4].on) = (4.5, -3.0, 2.0, false);
        let s = Speaker { bands: bands.clone(), ..Speaker::default() };
        let (level, back) = parse_apo(&write_apo(&s)).unwrap();
        assert_eq!(back, bands);
        assert!((level + s.headroom(0.0)).abs() < 0.06);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut s = Settings::default();
        s.speakers.insert("x".into(), Speaker::default());
        s.presets.insert("mine".into(), sliders([1.0; 10]));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, back);
        // Files from other versions may lack something.
        let old: Settings = serde_json::from_str(r#"{"speakers":{"x":{"on":true}}}"#).unwrap();
        assert!(old.speakers["x"].on && old.speakers["x"].room);
    }
}
