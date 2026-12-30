//! What a project is made of.

use crate::{
    curve::{Curve, Shape},
    time::{FrameRate, Time},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

pub const VERSION: u32 = 1;

pub type Id = u64;

/// The master bus. No track ever has this id.
pub const MASTER: Id = 0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub rate: u32,
    pub fps: FrameRate,
    pub tracks: Vec<Arc<Track>>,
    pub master: Arc<Track>,
    pub media: BTreeMap<Id, Arc<Media>>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub regions: Vec<Region>,
    /// The range that loops, and whether looping is on.
    #[serde(default)]
    pub loop_range: Option<(Time, Time)>,
    #[serde(default)]
    pub looping: bool,
    #[serde(default)]
    pub tempo: Tempo,
    #[serde(default = "yes")]
    pub auto_crossfade: bool,
    #[serde(default)]
    pub video: Option<Video>,
    #[serde(default)]
    pub notes: String,
    pub next_id: Id,
}

fn yes() -> bool {
    true
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tempo {
    pub bpm: f64,
    pub beats_per_bar: u32,
    /// Where bar 1 starts.
    pub offset: Time,
}

impl Default for Tempo {
    fn default() -> Self {
        Tempo { bpm: 120.0, beats_per_bar: 4, offset: Time::ZERO }
    }
}

impl Tempo {
    pub fn beat(&self) -> Time {
        Time::from_secs(60.0 / self.bpm.clamp(10.0, 999.0))
    }
    /// Bars and beats, both counted from 1.
    pub fn label(&self, t: Time) -> String {
        let beats = (t - self.offset).0 as f64 / self.beat().0 as f64;
        let b = (beats + 1e-9).floor() as i64;
        let per = self.beats_per_bar.max(1) as i64;
        format!("{}.{}.{:02}", b.div_euclid(per) + 1, b.rem_euclid(per) + 1, ((beats - b as f64) * 100.0).max(0.0) as i64)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub path: PathBuf,
    pub start: Time,
    pub len: Time,
    pub fps: FrameRate,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub path: PathBuf,
    pub name: String,
    pub len: Time,
    pub channels: u32,
    pub rate: u32,
    #[serde(default)]
    pub hash: String,
    /// Where it came from and under which licence, for the credits.
    #[serde(default)]
    pub credit: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: Id,
    pub t: Time,
    pub name: String,
    #[serde(default)]
    pub color: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub id: Id,
    pub start: Time,
    pub end: Time,
    pub name: String,
    #[serde(default)]
    pub color: u8,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    #[default]
    Audio,
    /// Sums other tracks. Has no clips of its own.
    Bus,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pin {
    #[default]
    None,
    Top,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub kind: TrackKind,
    #[serde(default)]
    pub color: u8,
    /// Later clips lie on top of earlier ones.
    #[serde(default)]
    pub clips: Vec<Arc<Clip>>,
    #[serde(default)]
    pub gain_db: f32,
    /// -1 is left, 1 is right.
    #[serde(default)]
    pub pan: f32,
    /// 0 is mono, 1 is unchanged, 2 is extra wide.
    #[serde(default = "one")]
    pub width: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    /// Keeps sounding when other tracks are soloed.
    #[serde(default)]
    pub solo_safe: bool,
    #[serde(default)]
    pub flip: bool,
    #[serde(default)]
    pub sync_lock: bool,
    #[serde(default)]
    pub pin: Pin,
    #[serde(default = "track_height")]
    pub height: f32,
    /// The bus this track feeds, or [`MASTER`].
    #[serde(default)]
    pub output: Id,
    #[serde(default)]
    pub sends: Vec<Send>,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub lanes: Vec<Lane>,
}

fn one() -> f32 {
    1.0
}
fn track_height() -> f32 {
    84.0
}

impl Track {
    pub fn new(id: Id, name: impl Into<String>, kind: TrackKind) -> Self {
        Track {
            id,
            name: name.into(),
            kind,
            color: (id % 8) as u8,
            clips: vec![],
            gain_db: 0.0,
            pan: 0.0,
            width: 1.0,
            mute: false,
            solo: false,
            solo_safe: false,
            flip: false,
            sync_lock: false,
            pin: Pin::None,
            height: track_height(),
            output: MASTER,
            sends: vec![],
            effects: vec![],
            lanes: vec![],
        }
    }
    pub fn end(&self) -> Time {
        self.clips.iter().map(|c| c.end()).max().unwrap_or_default()
    }
    pub fn lane(&self, target: &Target) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.target == *target)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Send {
    pub bus: Id,
    pub gain_db: f32,
    /// Taken before the fader.
    #[serde(default)]
    pub pre: bool,
}

/// What an automation lane controls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Volume,
    Pan,
    Effect { effect: Id, param: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub target: Target,
    pub curve: Curve,
    #[serde(default = "yes")]
    pub on: bool,
}

/// One effect in a rack. Parameters are stored by name, so a project still
/// opens when an effect gains or loses one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub id: Id,
    pub kind: String,
    #[serde(default = "yes")]
    pub on: bool,
    /// 0 is untouched, 1 is only the effect.
    #[serde(default = "one")]
    pub mix: f32,
    #[serde(default)]
    pub params: BTreeMap<String, f32>,
    /// Track that drives a compressor or gate, if not its own input.
    #[serde(default)]
    pub side: Option<Id>,
    /// A file the effect needs, such as the echo of a room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fade {
    pub len: Time,
    #[serde(default)]
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    pub media: Id,
    pub name: String,
    pub start: Time,
    pub len: Time,
    /// Where in the source the clip begins, in source time.
    pub offset: Time,
    /// 2 plays twice as fast.
    #[serde(default = "one_f64")]
    pub speed: f64,
    /// Semitones, on top of what `speed` does.
    #[serde(default)]
    pub pitch: f32,
    /// Change length without changing pitch.
    #[serde(default)]
    pub keep_pitch: bool,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub pan: f32,
    /// Volume line in decibels, timed from the clip's start.
    #[serde(default)]
    pub volume: Curve,
    #[serde(default)]
    pub fade_in: Fade,
    #[serde(default)]
    pub fade_out: Fade,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub reverse: bool,
    /// Repeats the source when the clip is longer than it.
    #[serde(default)]
    pub looped: bool,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub group: Option<Id>,
    #[serde(default)]
    pub color: Option<u8>,
}

fn one_f64() -> f64 {
    1.0
}

impl Clip {
    pub fn end(&self) -> Time {
        self.start + self.len
    }
    pub fn contains(&self, t: Time) -> bool {
        t >= self.start && t < self.end()
    }
    /// The source position heard at a time on the timeline.
    pub fn source_at(&self, t: Time) -> Time {
        self.offset + (t - self.start).scale(self.speed)
    }
    /// The volume line at a time on the timeline, in decibels.
    pub fn line_db(&self, t: Time) -> f32 {
        self.volume.at(t - self.start).unwrap_or(0.0)
    }
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Project {
            version: VERSION,
            name: "Untitled".into(),
            rate: 48_000,
            fps: FrameRate::default(),
            tracks: vec![],
            master: Arc::new(Track::new(MASTER, "Master", TrackKind::Bus)),
            media: BTreeMap::new(),
            markers: vec![],
            regions: vec![],
            loop_range: None,
            looping: false,
            tempo: Tempo::default(),
            auto_crossfade: true,
            video: None,
            notes: String::new(),
            next_id: 1,
        };
        p.add_track("Track 1", TrackKind::Audio);
        p.add_track("Track 2", TrackKind::Audio);
        p
    }
}

impl Project {
    pub fn new_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// The end of the last sound or of the picture, whichever is later.
    pub fn end(&self) -> Time {
        let clips = self.tracks.iter().map(|t| t.end()).max().unwrap_or_default();
        clips.max(self.video.as_ref().map_or(Time::ZERO, |v| v.start + v.len))
    }

    pub fn track_index(&self, id: Id) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }
    pub fn track(&self, id: Id) -> Option<&Track> {
        if id == MASTER { Some(&self.master) } else { self.tracks.iter().find(|t| t.id == id).map(|t| &**t) }
    }
    pub fn track_mut(&mut self, id: Id) -> Option<&mut Track> {
        if id == MASTER {
            return Some(Arc::make_mut(&mut self.master));
        }
        self.tracks.iter_mut().find(|t| t.id == id).map(Arc::make_mut)
    }

    /// Changes a track, if there is one with this id.
    pub fn with_track(&mut self, id: Id, change: impl FnOnce(&mut Track)) {
        if let Some(t) = self.track_mut(id) {
            change(t);
        }
    }

    /// Which track and which clip.
    pub fn find(&self, clip: Id) -> Option<(usize, usize)> {
        self.tracks.iter().enumerate().find_map(|(t, tr)| tr.clips.iter().position(|c| c.id == clip).map(|c| (t, c)))
    }
    pub fn clip(&self, id: Id) -> Option<&Clip> {
        self.find(id).map(|(t, c)| &*self.tracks[t].clips[c])
    }
    pub fn clip_mut(&mut self, id: Id) -> Option<&mut Clip> {
        let (t, c) = self.find(id)?;
        Some(Arc::make_mut(&mut Arc::make_mut(&mut self.tracks[t]).clips[c]))
    }
    pub fn clips(&self) -> impl Iterator<Item = (&Track, &Clip)> {
        self.tracks.iter().flat_map(|t| t.clips.iter().map(move |c| (&**t, &**c)))
    }

    /// How long a clip could be at its speed, or `None` when it can loop.
    pub fn source_len(&self, c: &Clip) -> Option<Time> {
        if c.looped { None } else { self.media.get(&c.media).map(|m| m.len) }
    }

    pub fn each_path(&mut self, mut f: impl FnMut(&mut PathBuf)) {
        for m in self.media.values_mut() {
            f(&mut Arc::make_mut(m).path);
        }
        if let Some(v) = &mut self.video {
            f(&mut v.path);
        }
        let files = |t: &mut Arc<Track>, f: &mut dyn FnMut(&mut PathBuf)| {
            if t.effects.iter().chain(t.clips.iter().flat_map(|c| &c.effects)).all(|e| e.file.is_none()) {
                return;
            }
            let t = Arc::make_mut(t);
            t.effects.iter_mut().filter_map(|e| e.file.as_mut()).for_each(&mut *f);
            for c in &mut t.clips {
                Arc::make_mut(c).effects.iter_mut().filter_map(|e| e.file.as_mut()).for_each(&mut *f);
            }
        };
        self.tracks.iter_mut().chain([&mut self.master]).for_each(|t| files(t, &mut f));
    }

    /// Whether sending `from` into `to` would feed a bus back into itself.
    pub fn would_loop(&self, from: Id, to: Id) -> bool {
        let mut todo = vec![to];
        let mut seen = vec![];
        while let Some(id) = todo.pop() {
            if id == from {
                return true;
            }
            if id == MASTER || seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if let Some(t) = self.track(id) {
                todo.push(t.output);
                todo.extend(t.sends.iter().map(|s| s.bus));
            }
        }
        false
    }

    /// Fixes anything a hand-edited or damaged file could get wrong, so the
    /// rest of the program can rely on it.
    pub fn repair(&mut self) {
        self.rate = self.rate.clamp(8_000, 192_000);
        if self.fps.num == 0 || self.fps.den == 0 {
            self.fps = FrameRate::default();
        }
        if !self.tempo.bpm.is_finite() || self.tempo.bpm < 10.0 {
            self.tempo = Tempo::default();
        }
        let buses: Vec<Id> = self.tracks.iter().filter(|t| t.kind == TrackKind::Bus).map(|t| t.id).collect();
        let mut top = 0;
        for t in &mut self.tracks {
            let t = Arc::make_mut(t);
            top = top.max(t.id);
            if t.output != MASTER && !buses.contains(&t.output) {
                t.output = MASTER;
            }
            t.sends.retain(|s| buses.contains(&s.bus));
            t.effects.iter().for_each(|e| top = top.max(e.id));
            for c in &mut t.clips {
                let c = Arc::make_mut(c);
                top = top.max(c.id).max(c.group.unwrap_or(0));
                c.effects.iter().for_each(|e| top = top.max(e.id));
                c.len = c.len.max(Time(1));
                if !c.speed.is_finite() || c.speed <= 0.0 {
                    c.speed = 1.0;
                }
                c.volume.keys.sort_by_key(|k| k.t);
            }
        }
        self.master.effects.iter().for_each(|e| top = top.max(e.id));
        for id in self.media.keys().chain(self.markers.iter().map(|m| &m.id)).chain(self.regions.iter().map(|r| &r.id)) {
            top = top.max(*id);
        }
        self.next_id = self.next_id.max(top + 1);
        // Break routing loops by sending the offender to the master.
        for i in 0..self.tracks.len() {
            let (id, out) = (self.tracks[i].id, self.tracks[i].output);
            if self.would_loop(id, out) {
                Arc::make_mut(&mut self.tracks[i]).output = MASTER;
            }
            let bad: Vec<Id> = self.tracks[i].sends.iter().map(|s| s.bus).filter(|b| self.would_loop(id, *b)).collect();
            if !bad.is_empty() {
                Arc::make_mut(&mut self.tracks[i]).sends.retain(|s| !bad.contains(&s.bus));
            }
        }
    }
}
