//! An open project and everything that can be done with it. Knows nothing
//! about drawing, so it can be tested without a window.

use crate::{
    actions::{Action, Keys},
    library::Library,
    settings::{Settings, data_dir, state_dir},
    timeline::View,
};
use foley_core::{edit::Rack, *};
use foley_dsp::analysis::{self, Peaks};
use foley_engine::{
    Builder, Controls, Missing, Player, Render,
    device::{self, Output},
    input::{self, Recorder, Times},
    loudness::{self, Loudness},
    player, prepare,
};
use foley_media::{Pcm, Pool, Source, video};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

pub type Wake = Arc<dyn Fn() + std::marker::Send + Sync>;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Ripple,
    Roll,
    Razor,
    Slip,
    Slide,
    Stretch,
    Pen,
    Range,
    Hand,
}

pub struct Toast {
    pub text: String,
    pub bad: bool,
    pub born: Instant,
}

/// Files on their way in.
struct Batch {
    paths: Vec<PathBuf>,
    to: Place,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Only list them.
    Bin,
    /// One after another on a track. `peak` lines up the loudest moment.
    Track { track: Id, at: Time, peak: bool },
    /// Each on its own new track, all at one time.
    NewTracks { at: Time },
    /// In place of clips, keeping their timing and effects.
    Swap(Vec<Id>),
}

/// What came back from a file dialog.
pub enum Picked {
    Open(PathBuf),
    SaveAs(PathBuf),
    Import(Vec<PathBuf>),
    Export(PathBuf),
    Folder(PathBuf),
    Collect(PathBuf),
    Relink(PathBuf),
    Video(PathBuf),
    Echo(Rack, Id, PathBuf),
    Plugins(PathBuf),
}

/// The finished mix, drawn on the master row.
#[derive(Default)]
pub struct Mix {
    pub peaks: Option<Peaks>,
    pub loudness: Option<Loudness>,
    /// Loudness every tenth of a second, in LUFS.
    pub over_time: Vec<f32>,
    /// What could be better.
    pub findings: Vec<crate::check::Finding>,
}

/// A name, an effect, and its settings.
type Listen = (&'static str, &'static str, &'static [(&'static str, f32)]);

/// Ways to hear the mix.
pub const LISTEN: &[Listen] = &[
    ("Normal", "", &[]),
    ("One speaker (mono)", "gain", &[("route", 1.0)]),
    ("Phone", "speaker", &[("type", 2.0)]),
    ("Laptop", "speaker", &[("type", 5.0)]),
    ("From the next room", "speaker", &[("type", 4.0)]),
    ("Only the lows", "filter", &[("type", 0.0), ("cutoff", 180.0)]),
];

pub struct VideoState {
    pub preview: video::Preview,
    pub path: PathBuf,
    pub cuts: Vec<usize>,
    pub motion: Vec<f32>,
    pub seen: usize,
}

/// Listens to a sound without putting it in the project.
struct Audition {
    ctl: Controls,
    player: Arc<Mutex<Player>>,
    _output: Option<Output>,
    path: PathBuf,
    waiting: bool,
}

/// A new version of the video on its way in.
struct Swap {
    video: Video,
    preview: video::Preview,
    old: Vec<video::Sign>,
    found: Option<Receiver<Vec<Option<usize>>>>,
}

/// A recording that is running.
pub struct Take {
    mic: Recorder,
    data: Vec<f32>,
    pub track: Id,
    /// Where it was started. Anything earlier is not kept.
    pub from: Time,
    /// Which second of the project was heard when.
    heard: Times,
    noted: Option<Instant>,
    pub peak: f32,
    /// The level every hundredth of a second, for drawing.
    pub wave: Vec<f32>,
}

/// Something to finish before a project may be closed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum After {
    New,
    Open,
    OpenRecent(usize),
    Sample,
    Quit,
}

pub struct Session {
    pub history: History,
    pub path: Option<PathBuf>,
    pub pool: Pool,
    pub settings: Settings,
    pub keys: Keys,
    pub tool: Tool,
    pub sel: Vec<Id>,
    /// The track that new things go to.
    pub track: Id,
    pub cursor: Time,
    pub range: Option<(Time, Time)>,
    pub playing: bool,
    pub speed: f32,
    began: Time,
    stop_at: Option<Time>,
    pub view: View,
    pub toasts: Vec<Toast>,
    pub missing: Vec<Missing>,
    batches: Vec<Batch>,
    pub picked: (Sender<Picked>, Receiver<Picked>),
    pub ask: Option<After>,
    pub quit: bool,
    pub drag_name: String,
    clips: Vec<(usize, Clip)>,
    effects: Vec<Effect>,
    pub library: Library,
    pub mix: Mix,
    mix_job: Option<(Receiver<Mix>, Arc<AtomicBool>)>,
    mixed: Option<Arc<Project>>,
    changed_at: Instant,
    pub video: Option<VideoState>,
    swap: Option<Swap>,
    pub live: Option<loudness::Live>,
    pub spectrum: analysis::Spectrum,
    pub scope: Vec<[f32; 2]>,
    tap: Vec<[f32; 2]>,
    pub load: f32,
    pub levels: HashMap<Id, [f32; 2]>,
    /// Which entry of [`LISTEN`] is on.
    pub listen: usize,
    pub metronome: bool,
    taps: Vec<Instant>,
    audition: Option<Audition>,
    builder: Builder,
    ctl: Controls,
    player: Arc<Mutex<Player>>,
    pub output: Option<Output>,
    pub take: Option<Take>,
    /// The output being measured, and the answer once it is there.
    measuring: Option<(String, Receiver<Result<f32, String>>)>,
    pub inputs: Vec<device::Info>,
    pub devices: Vec<device::Info>,
    retry_at: Option<Instant>,
    pub plugins: crate::plugins::Found,
    /// Names of plugins that crashed and were not started again.
    pub crashed: Vec<String>,
    looking: Option<Receiver<crate::plugins::Found>>,
    built: Option<Arc<Project>>,
    dirty: bool,
    saved_auto: (Instant, Option<Arc<Project>>),
    pub silent: bool,
    wake: Wake,
    seed: u64,
}

pub const RATE: u32 = 48_000;

impl Session {
    /// `silent` opens no sound device. Used by tests.
    pub fn new(settings: Settings, silent: bool, wake: Wake) -> Self {
        let (player, ctl) = player(RATE);
        let w = wake.clone();
        let project = Project::default();
        let track = project.tracks[0].id;
        let mut s = Session {
            history: History::new(project),
            path: None,
            pool: Pool::new(RATE, move || w()),
            keys: Keys::new(settings.keymap, &settings.keys),
            tool: Tool::Select,
            sel: vec![],
            track,
            cursor: Time::ZERO,
            range: None,
            playing: false,
            speed: 1.0,
            began: Time::ZERO,
            stop_at: None,
            view: View::default(),
            toasts: vec![],
            missing: vec![],
            batches: vec![],
            picked: channel(),
            ask: None,
            quit: false,
            drag_name: String::new(),
            clips: vec![],
            effects: vec![],
            library: Library::new(&settings.folders, wake.clone()),
            mix: Mix::default(),
            mix_job: None,
            mixed: None,
            changed_at: Instant::now(),
            video: None,
            swap: None,
            live: loudness::Live::new(RATE),
            spectrum: analysis::Spectrum::new(RATE as f32, 96),
            scope: vec![],
            tap: vec![],
            load: 0.0,
            levels: HashMap::new(),
            listen: 0,
            metronome: false,
            taps: vec![],
            audition: None,
            builder: Builder::default(),
            ctl,
            player: Arc::new(Mutex::new(player)),
            output: None,
            take: None,
            measuring: None,
            inputs: vec![],
            devices: vec![],
            retry_at: None,
            plugins: Default::default(),
            crashed: vec![],
            looking: None,
            built: None,
            dirty: true,
            saved_auto: (Instant::now(), None),
            silent,
            wake,
            seed: 1,
            settings,
        };
        s.ctl.volume(loud(s.settings.volume));
        s.open_output();
        if !silent {
            s.find_plugins(false);
        }
        s
    }

    /// Looks for plugins in the background.
    pub fn find_plugins(&mut self, again: bool) {
        if again {
            crate::plugins::forget();
        }
        let (tx, rx) = channel();
        let (folders, wake) = (crate::plugins::folders(&self.settings), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::plugins::scan(&folders));
            wake();
        });
        self.looking = Some(rx);
    }
    pub fn finding_plugins(&self) -> bool {
        self.looking.is_some()
    }

    fn poll_plugins(&mut self) {
        if let Some(found) = self.looking.as_ref().and_then(|r| r.try_recv().ok()) {
            self.looking = None;
            // A project may be open that uses them already.
            self.dirty |= !found.names.is_empty();
            self.mixed = None;
            self.plugins = found;
        }
        for name in foley_plugins::crashed() {
            self.complain(format!("{name} stopped working. The sound passes it unchanged. You can start it again in the list of effects."));
            if !self.crashed.contains(&name) {
                self.crashed.push(name);
            }
        }
    }

    /// Starts a plugin that crashed again.
    pub fn restart_plugin(&mut self, s: &foley_dsp::Spec) {
        self.crashed.retain(|n| n != s.name);
        self.builder.renew(s.kind);
        self.dirty = true;
    }

    pub fn project(&self) -> &Arc<Project> {
        self.history.project()
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), bad: false, born: Instant::now() });
    }
    pub fn complain(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.toasts.iter().any(|t| t.text == text) {
            self.toasts.push(Toast { text, bad: true, born: Instant::now() });
        }
    }

    // ---- Sound output -----------------------------------------------------

    pub fn open_output(&mut self) {
        if self.silent {
            return;
        }
        self.output = None;
        self.devices = device::outputs();
        self.inputs = input::inputs();
        let want = self.settings.device.clone();
        let first = Output::open(want.as_deref(), self.player.clone(), RATE, None);
        match (first, want) {
            (Ok(o), _) => self.output = Some(o),
            (Err(e), Some(_)) => match Output::open(None, self.player.clone(), RATE, None) {
                Ok(o) => {
                    self.complain(format!("{e}. Using {} instead.", o.info.name));
                    self.output = Some(o);
                }
                Err(e) => self.no_output(e.to_string()),
            },
            (Err(e), None) => self.no_output(e.to_string()),
        }
    }

    fn no_output(&mut self, why: String) {
        self.complain(why);
        self.retry_at = Some(Instant::now() + Duration::from_secs(3));
    }

    pub fn set_device(&mut self, id: Option<String>) {
        self.settings.device = id;
        self.settings.save();
        self.audition = None;
        self.open_output();
        if let Some(o) = self.output.as_ref().map(|o| o.info.clone())
            && o.bluetooth
            && !self.settings.delay.contains_key(&o.id)
        {
            self.toast("Bluetooth speakers are often late. Choose \"Measure its delay\" in this menu to keep picture and sound together.");
        }
    }

    /// Changes how the mix is heard, without changing the mix.
    pub fn listen_as(&mut self, i: usize) {
        self.listen = i.min(LISTEN.len() - 1);
        let (_, kind, set) = LISTEN[self.listen];
        self.ctl.monitor(foley_dsp::spec(kind).map(|s| {
            let mut slot = foley_dsp::Slot::new(s, RATE as f32);
            for (k, v) in set {
                if let Some(i) = s.index(k) {
                    slot.fx.set(i, *v);
                }
            }
            slot.reset();
            slot
        }));
    }

    fn tap(&mut self) {
        let now = Instant::now();
        if self.taps.last().is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            self.taps.clear();
        }
        self.taps.push(now);
        let n = self.taps.len();
        if n < 4 {
            return self.toast(format!("Keep tapping: {} more", 4 - n));
        }
        let secs = (now - self.taps[0]).as_secs_f64() / (n - 1) as f64;
        let bpm = (60.0 / secs * 10.0).round() / 10.0;
        self.history.edit("Tap tempo", |p| p.tempo.bpm = bpm.clamp(20.0, 400.0));
        self.toast(format!("{bpm:.1} beats per minute"));
    }

    pub fn set_volume(&mut self, v: f32) {
        self.settings.volume = v.clamp(0.0, 1.0);
        self.ctl.volume(loud(self.settings.volume));
    }

    /// Finds out how late the speaker in use really is, with the microphone.
    fn measure_delay(&mut self) {
        let Some(o) = self.output.as_ref().map(|o| o.info.clone()) else {
            return self.toast("There is no sound output.");
        };
        if self.measuring.is_some() {
            return;
        }
        self.stop();
        self.audition = None;
        let (tx, rx) = channel();
        let (id, mic, wake) = (o.id.clone(), self.settings.input.clone(), self.wake.clone());
        let volume = loud(self.settings.volume);
        std::thread::spawn(move || {
            let _ = tx.send(input::measure_delay(Some(&id), mic.as_deref(), volume, RATE).map_err(|e| e.to_string()));
            wake();
        });
        self.measuring = Some((o.id, rx));
        self.toast(format!("Listening to {} for five seconds. Please be quiet.", o.name));
    }
    pub fn is_measuring(&self) -> bool {
        self.measuring.is_some()
    }

    fn poll_measuring(&mut self) {
        let Some((id, rx)) = &self.measuring else { return };
        let Ok(got) = rx.try_recv() else { return };
        let id = id.clone();
        self.measuring = None;
        match got {
            Ok(ms) => {
                self.settings.delay.insert(id, ms);
                self.settings.save();
                let frames = ms as f64 / 1000.0 * self.project().fps.fps();
                self.toast(format!(
                    "The sound arrives {ms:.0} ms later than the system says ({frames:.1} frames). The picture now waits for it."
                ));
            }
            Err(e) => self.complain(e),
        }
    }

    // ---- Recording --------------------------------------------------------

    fn record(&mut self) {
        if self.take.is_some() {
            return self.finish_take();
        }
        if !self.project().track(self.track).is_some_and(|t| t.kind == TrackKind::Audio) {
            return self.toast("Select an audio track to record onto.");
        }
        let mic = match Recorder::open(self.settings.input.as_deref(), RATE) {
            Ok(m) => m,
            Err(e) => return self.complain(e.to_string()),
        };
        self.take = Some(Take {
            mic,
            data: vec![],
            track: self.track,
            from: self.cursor,
            heard: Times::default(),
            noted: None,
            peak: 0.0,
            wave: vec![],
        });
        // A loop would record over itself.
        self.ctl.set_loop(None);
        self.speed = 1.0;
        self.play_from(self.cursor);
    }

    fn poll_take(&mut self) {
        let last = self.ctl.last;
        let Some(t) = &mut self.take else { return };
        t.mic.take(&mut t.data);
        t.peak = t.mic.take_peak().max(t.peak * 0.9);
        let step = RATE as usize / 100 * t.mic.channels;
        while (t.wave.len() + 1) * step <= t.data.len() {
            let part = &t.data[t.wave.len() * step..][..step];
            t.wave.push(part.iter().fold(0.0, |m, v| m.max(v.abs())));
        }
        if let Some(r) = last.filter(|r| r.playing && r.speed == 1.0 && t.noted != Some(r.at)) {
            t.heard.add(r.at, r.pos as f64 / RATE as f64);
            t.noted = Some(r.at);
        }
    }

    /// Puts the recording where it was played along with, corrected for the
    /// delay of speaker and microphone.
    pub fn finish_take(&mut self) {
        self.poll_take();
        let Some(mut t) = self.take.take() else { return };
        self.stop();
        self.dirty = true;
        self.cursor = t.from;
        // When second zero of the project was heard, and when the first sample was recorded.
        let (Some(zero), Some(first)) = (t.heard.zero(), t.mic.first()) else {
            return self.complain("Nothing was recorded.");
        };
        let since = if first > zero { (first - zero).as_secs_f64() } else { -(zero - first).as_secs_f64() };
        let start = Time::from_secs(since) - self.extra_delay();
        let ch = t.mic.channels;
        // Whatever was heard before the starting point is cut off.
        let skip = (t.from - start).samples(RATE).max(0) as usize;
        let side = |c: usize| t.data.iter().skip(skip * ch + c.min(ch - 1)).step_by(ch).copied().collect::<Vec<f32>>();
        let (l, r) = (side(0), side(1));
        if l.len() < RATE as usize / 20 {
            return self.toast("The recording was too short to keep.");
        }
        if t.mic.lost() > 0 {
            self.complain("The computer was too busy for a moment, so parts of the recording are missing.");
        }
        let name = self.project().track(t.track).map(|t| format!("{} take", t.name)).unwrap_or("Take".into());
        self.keep_sound(&name, l, r, Place::Track { track: t.track, at: start.max(t.from), peak: false });
    }

    /// Extra delay of the output in use, as measured.
    pub fn extra_delay(&self) -> Time {
        let ms = self.output.as_ref().and_then(|o| self.settings.delay.get(&o.info.id)).copied().unwrap_or(0.0);
        Time::from_ms(ms as f64)
    }

    // ---- Once per frame ---------------------------------------------------

    /// Takes in finished work and keeps the mixer up to date. `held` is true
    /// while a mouse button is down.
    pub fn tick(&mut self, held: bool) {
        if self.history.is_dragging() && !held && self.view.drag.is_none() {
            let name = std::mem::take(&mut self.drag_name);
            self.history.finish_drag(if name.is_empty() { "Change" } else { &name });
        }
        let done = self.pool.poll();
        if !done.is_empty() {
            self.dirty = true;
            for (p, e) in &done {
                if let Some(e) = e
                    && (self.project().media.values().any(|m| m.path == *p) || self.batches.iter().any(|b| b.paths.contains(p)))
                {
                    self.complain(e.to_string());
                }
            }
            self.settle();
        }
        self.library.poll();
        self.poll_picked();
        self.sync();
        self.follow_sound();
        self.poll_video();
        self.poll_swap();
        self.poll_mix();
        self.poll_audition();
        self.poll_take();
        self.poll_measuring();
        self.poll_plugins();
        if self.output.as_ref().is_some_and(|o| o.is_lost()) {
            let name = self.output.as_ref().map(|o| o.info.name.clone()).unwrap_or_default();
            self.output = None;
            self.complain(format!("{name} was disconnected."));
            self.open_output();
        }
        if self.retry_at.is_some_and(|t| t < Instant::now()) {
            self.retry_at = None;
            if self.output.is_none() {
                self.open_output();
            }
        }
        self.toasts.retain(|t| t.born.elapsed() < Duration::from_secs(if t.bad { 9 } else { 4 }));
        self.autosave();
        // Whatever no longer exists can no longer be selected.
        let p = self.history.project().clone();
        self.sel.retain(|i| p.clip(*i).is_some());
        if p.track(self.track).is_none() {
            self.track = p.tracks.first().map_or(MASTER, |t| t.id);
        }
    }

    /// Whether something is moving, so the window should keep drawing.
    pub fn busy(&self) -> bool {
        self.playing
            || self.swap.is_some()
            || self.measuring.is_some()
            || self.mix_job.is_some()
            || self.pool.loading() > 0
            || self.audition.as_ref().is_some_and(|a| a.waiting || a.ctl.last.is_some_and(|r| r.playing))
    }

    /// Whether the picture of the mix is out of date and will be made again soon.
    pub fn mix_due(&self) -> bool {
        self.mixed.as_ref().is_none_or(|m| !Arc::ptr_eq(m, self.history.project()))
    }

    /// Hands a new graph to the audio thread when the project has changed.
    fn sync(&mut self) {
        let p = self.history.project().clone();
        let new = self.built.as_ref().is_none_or(|b| !Arc::ptr_eq(b, &p));
        if new {
            self.changed_at = Instant::now();
        }
        if (new || self.dirty) && self.ctl.ready() {
            for m in p.media.values() {
                self.pool.request(&m.path);
            }
            let fresh = self.built.is_none();
            let (g, missing) = self.builder.build(&p, &mut self.pool, fresh);
            self.ctl.send(g);
            let beat = p.tempo.beat().secs() * RATE as f64;
            let click = foley_engine::Click { beat, offset: p.tempo.offset.secs() * RATE as f64, per_bar: p.tempo.beats_per_bar };
            self.ctl.click(self.metronome.then_some(click));
            self.ctl.set_loop(if p.looping { p.loop_range.map(|(a, b)| (a.samples(RATE), b.samples(RATE))) } else { None });
            self.missing = missing.into_iter().filter(|m| self.pool.error(&m.0).is_some()).collect();
            self.built = Some(p);
            self.dirty = false;
            if self.silent {
                // With no sound card, somebody has to pick up the graph.
                self.pretend(64);
            }
        }
    }

    /// Runs the player without a device.
    pub fn pretend(&mut self, samples: usize) -> Vec<f32> {
        let mut out = vec![0.0; samples * 2];
        if let Ok(mut p) = self.player.lock() {
            p.fill(&mut out, 2, Duration::ZERO);
        }
        out
    }

    fn follow_sound(&mut self) {
        if let Some((pos, moving)) = self.ctl.heard()
            && self.playing
        {
            if moving {
                self.cursor = (Time::from_samples(pos, RATE) - self.extra_delay()).max(Time::ZERO);
                let end = self.stop_at;
                if end.is_some_and(|e| self.cursor >= e) {
                    let back = self.began;
                    self.stop();
                    self.cursor = back;
                } else if self.cursor > self.project().end() + Time::from_secs(2.0) && !self.project().looping && self.take.is_none() {
                    self.stop();
                }
            }
            self.load = self.ctl.last.map_or(0.0, |r| r.load);
        }
        self.tap.clear();
        while let Ok(f) = self.ctl.tap.pop() {
            self.tap.push(f);
        }
        if self.playing && !self.tap.is_empty() {
            if let Some(l) = &mut self.live {
                l.add(&self.tap);
            }
            self.tap.iter().for_each(|f| self.spectrum.push((f[0] + f[1]) * 0.5));
            self.scope.clear();
            let skip = self.tap.len().saturating_sub(600);
            self.scope.extend(&self.tap[skip..]);
        }
        self.spectrum.update(if self.playing { 1.4 } else { 3.0 });
        // Meters fall slowly so that short peaks can be read.
        let ids: Vec<Id> = self.project().tracks.iter().map(|t| t.id).chain([MASTER]).collect();
        for id in ids {
            let now = self.builder.meter(id).take_peak();
            let l = self.levels.entry(id).or_default();
            for ch in 0..2 {
                l[ch] = now[ch].max(l[ch] * 0.86);
                if l[ch] < 1e-4 {
                    l[ch] = 0.0;
                }
            }
        }
    }

    pub fn reduction(&mut self, track: Id, slot: usize) -> f32 {
        self.builder.meter(track).reduction.get(slot).map_or(0.0, |r| f32::from_bits(r.load(Relaxed)))
    }

    // ---- Transport --------------------------------------------------------

    pub fn play_from(&mut self, at: Time) {
        self.audition = None;
        self.began = at;
        self.cursor = at;
        self.playing = true;
        self.ctl.speed(self.speed);
        self.ctl.play(at.samples(RATE));
        if let Some(l) = &mut self.live {
            l.reset();
        }
    }

    pub fn stop(&mut self) {
        self.ctl.stop();
        self.playing = false;
        self.speed = 1.0;
        self.stop_at = None;
        self.ctl.speed(1.0);
    }

    pub fn toggle(&mut self) {
        if self.take.is_some() {
            return self.finish_take();
        }
        if self.playing {
            self.stop();
            if self.settings.back_to_start {
                self.cursor = self.began;
            }
            return;
        }
        let p = self.project();
        let mut at = self.cursor;
        if let Some((a, b)) = p.loop_range.filter(|_| p.looping)
            && (at < a || at >= b)
        {
            at = a;
        }
        if at >= p.end() {
            at = Time::ZERO;
        }
        self.speed = 1.0;
        self.play_from(at);
    }

    pub fn go_to(&mut self, t: Time) {
        self.cursor = t.max(Time::ZERO);
        self.stop_at = None;
        self.ctl.seek(self.cursor.samples(RATE));
    }

    /// Moves the playhead while it is dragged, and lets it be heard.
    pub fn scrub_to(&mut self, t: Time) {
        let t = t.max(Time::ZERO);
        if t == self.cursor {
            return;
        }
        self.cursor = t;
        if self.playing {
            self.ctl.seek(t.samples(RATE));
        } else if self.settings.scrub {
            self.ctl.speed(1.0);
            self.ctl.scrub(t.samples(RATE));
        }
    }

    fn shuttle(&mut self, dir: f32) {
        self.speed = if self.playing && self.speed.signum() == dir { (self.speed * 2.0).clamp(-8.0, 8.0) } else { dir };
        self.play_from(self.cursor);
    }

    // ---- Files ------------------------------------------------------------

    /// Asks for a file without holding up the window.
    pub fn pick(&self, make: impl FnOnce(rfd::FileDialog) -> Option<Picked> + std::marker::Send + 'static) {
        let (tx, wake) = (self.picked.0.clone(), self.wake.clone());
        let dir = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        std::thread::spawn(move || {
            let mut d = rfd::FileDialog::new();
            if let Some(dir) = dir {
                d = d.set_directory(dir);
            }
            if let Some(p) = make(d) {
                let _ = tx.send(p);
                wake();
            }
        });
    }

    fn poll_picked(&mut self) {
        while let Ok(p) = self.picked.1.try_recv() {
            match p {
                Picked::Open(p) => self.open(&p),
                Picked::SaveAs(mut p) => {
                    if p.extension().is_none_or(|e| e != "foley") {
                        p.set_extension("foley");
                    }
                    self.save_to(&p);
                    if let Some(a) = self.ask.take() {
                        self.after(a);
                    }
                }
                Picked::Import(l) => self.import(l, Place::Bin),
                Picked::Folder(p) => {
                    if !self.settings.folders.contains(&p) {
                        self.settings.folders.push(p);
                        self.settings.save();
                    }
                    self.library.scan(&self.settings.folders);
                }
                Picked::Collect(p) => self.collect(&p),
                Picked::Relink(p) => self.relink(&p),
                Picked::Video(p) => self.replace_video(&p),
                Picked::Plugins(p) => {
                    self.settings.plugin_folders.push(p);
                    self.settings.save();
                    self.find_plugins(false);
                }
                Picked::Echo(place, id, path) => {
                    self.pool.request(&path);
                    self.history.edit("Load a space", |p| {
                        if let Some(e) = p.rack_mut(place).and_then(|r| r.iter_mut().find(|e| e.id == id)) {
                            e.file = Some(path);
                            e.params.insert("space".into(), 0.0);
                        }
                    });
                }
                // The export window picks these up itself.
                Picked::Export(p) => self.view.export_to = Some(p),
            }
        }
    }

    pub fn open(&mut self, path: &Path) {
        if path.extension().is_some_and(|e| e == "otio") {
            let got = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| foley_link::from_otio(&t));
            return match got {
                Ok(p) => {
                    self.replace(p);
                    self.toast("Opened. Save it as a Foleybench project to keep your changes.");
                }
                Err(e) => self.complain(e),
            };
        }
        match foley_core::load(path) {
            Ok(p) => {
                self.replace(p);
                self.path = Some(path.into());
                self.settings.remember(path);
                self.settings.save();
            }
            Err(e) => self.complain(e.to_string()),
        }
    }

    pub fn replace(&mut self, p: Project) {
        self.stop();
        self.history = History::new(p);
        self.path = None;
        (self.sel, self.range, self.video, self.built) = (vec![], None, None, None);
        self.cursor = Time::ZERO;
        self.view.fit = true;
        self.mix = Mix::default();
        self.dirty = true;
    }

    pub fn save(&mut self) {
        match self.path.clone() {
            Some(p) => self.save_to(&p),
            None => self.pick_save(),
        }
    }

    fn pick_save(&self) {
        let name = format!("{}.foley", self.project().name);
        self.pick(move |d| {
            d.set_title("Save project").set_file_name(name).add_filter("Foleybench project", &["foley"]).save_file().map(Picked::SaveAs)
        });
    }

    pub fn save_to(&mut self, path: &Path) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
        self.history.finish_drag("Change");
        let mut p = (**self.project()).clone();
        p.name = name;
        match foley_core::save(&p, path) {
            Ok(()) => {
                self.history.mark_saved();
                self.path = Some(path.into());
                self.settings.remember(path);
                self.settings.save();
                let _ = std::fs::remove_file(auto_path());
                self.toast(format!("Saved {}", path.file_name().unwrap_or_default().to_string_lossy()));
            }
            Err(e) => self.complain(e.to_string()),
        }
    }

    /// Continues with what was asked, once the project is safe.
    pub fn after(&mut self, a: After) {
        self.ask = None;
        match a {
            After::New => self.replace(Project::default()),
            After::Open => {
                self.pick(|d| d.set_title("Open project").add_filter("Projects", &["foley", "otio"]).pick_file().map(Picked::Open))
            }
            After::OpenRecent(i) => {
                if let Some(p) = self.settings.recent.get(i).cloned() {
                    self.open(&p);
                }
            }
            After::Sample => crate::demo::fill(self, &data_dir().join("sample")),
            After::Quit => {
                let _ = std::fs::remove_file(auto_path());
                self.quit = true;
            }
        }
    }
    pub fn safely(&mut self, a: After) {
        if self.history.is_changed() { self.ask = Some(a) } else { self.after(a) }
    }

    fn autosave(&mut self) {
        let p = self.history.project().clone();
        let known = self.saved_auto.1.as_ref().is_some_and(|b| Arc::ptr_eq(b, &p));
        if self.silent
            || known
            || self.saved_auto.0.elapsed() < Duration::from_secs(20)
            || self.history.is_dragging()
            || !self.history.is_changed()
        {
            return;
        }
        let file = auto_path();
        let from = self.path.clone();
        self.saved_auto = (Instant::now(), Some(p.clone()));
        std::thread::spawn(move || {
            if let Some(d) = file.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = foley_core::save(&p, &file);
            let _ = std::fs::write(file.with_extension("from"), from.map(|p| p.to_string_lossy().to_string()).unwrap_or_default());
        });
    }

    /// Work left behind by a run that did not end properly.
    pub fn recoverable() -> Option<(PathBuf, Option<PathBuf>)> {
        let dir = state_dir().join("autosave");
        let list = std::fs::read_dir(dir).ok()?;
        list.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "foley" || e == "otio")).find_map(|p| {
            let pid = p.file_stem()?.to_str()?.to_string();
            if Path::new("/proc").join(&pid).exists() {
                return None;
            }
            let from = std::fs::read_to_string(p.with_extension("from")).ok().filter(|s| !s.is_empty()).map(PathBuf::from);
            Some((p, from))
        })
    }
    pub fn recover(&mut self, file: &Path, from: Option<PathBuf>) {
        match foley_core::load(file) {
            Ok(p) => {
                self.replace(Project::default());
                self.history.edit("Recover", |q| *q = p);
                self.path = from;
                self.toast("Recovered. Save it to keep it.");
            }
            Err(e) => self.complain(e.to_string()),
        }
        Self::forget(file);
    }
    pub fn forget(file: &Path) {
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(file.with_extension("from"));
    }

    pub fn collect(&mut self, dir: &Path) {
        let mut p = (**self.project()).clone();
        let media = dir.join("media");
        if let Err(e) = std::fs::create_dir_all(&media) {
            return self.complain(e.to_string());
        }
        let mut failed = None;
        p.each_path(|m| {
            let mut to = media.join(m.file_name().unwrap_or_default());
            let mut n = 2;
            // Two different files may share a name.
            while to.exists() && foley_media::file_hash(&to).ok() != foley_media::file_hash(m).ok() {
                let stem = m.file_stem().unwrap_or_default().to_string_lossy();
                to = media.join(format!("{stem} {n}.{}", m.extension().unwrap_or_default().to_string_lossy()));
                n += 1;
            }
            if !to.exists()
                && let Err(e) = std::fs::copy(&*m, &to)
            {
                failed = Some(format!("{}: {e}", m.display()));
                return;
            }
            *m = to;
        });
        if let Some(e) = failed {
            return self.complain(format!("Not everything could be copied. {e}"));
        }
        let file = dir.join(format!("{}.foley", p.name));
        match foley_core::save(&p, &file) {
            Ok(()) => self.toast(format!("Collected into {}", dir.display())),
            Err(e) => self.complain(e.to_string()),
        }
    }

    /// Looks for missing files by name anywhere below a folder.
    pub fn relink(&mut self, dir: &Path) {
        let mut found: HashMap<std::ffi::OsString, PathBuf> = HashMap::new();
        crate::library::walk(dir, 8, &mut |p| {
            if let Some(n) = p.file_name() {
                found.entry(n.into()).or_insert_with(|| p.into());
            }
        });
        let gone: Vec<PathBuf> = self.missing.iter().map(|m| m.0.clone()).collect();
        let mut n = 0;
        self.history.edit("Find missing files", |p| {
            p.each_path(|m| {
                if gone.contains(m)
                    && let Some(new) = m.file_name().and_then(|n| found.get(n))
                {
                    *m = new.clone();
                    n += 1;
                }
            });
        });
        let left = gone.len().saturating_sub(n);
        if left > 0 { self.complain(format!("Found {n} of {} files.", gone.len())) } else { self.toast(format!("Found all {n} files.")) }
    }

    // ---- Bringing in sound and video --------------------------------------

    pub fn import(&mut self, paths: Vec<PathBuf>, to: Place) {
        let mut sounds = vec![];
        for p in paths {
            if p.is_dir() {
                crate::library::walk(&p, 6, &mut |f| sounds.push(f.to_path_buf()));
            } else if p.extension().is_some_and(|e| e == "foley") {
                return self.open(&p);
            } else if foley_media::is_video(&p) {
                self.add_video(&p);
            } else {
                sounds.push(p);
            }
        }
        if !sounds.is_empty() {
            sounds.iter().for_each(|p| self.pool.request(p));
            self.batches.push(Batch { paths: sounds, to });
            self.settle();
        }
    }

    pub fn add_video(&mut self, path: &Path) {
        // With sounds already in place, a second video is a new version of the first.
        if self.project().video.is_some() && self.project().clips().next().is_some() {
            return self.replace_video(path);
        }
        let info = match video::probe(path) {
            Ok(i) => i,
            Err(e) => return self.complain(e.to_string()),
        };
        let Some((fps, width, height)) = info.video else {
            // A sound inside a video container.
            self.pool.request(path);
            self.batches.push(Batch { paths: vec![path.into()], to: Place::Bin });
            return;
        };
        let v = Video { path: path.into(), start: Time::ZERO, len: info.len, fps, width, height };
        let at_first = self.project().clips().next().is_none();
        self.history.edit("Add video", |p| {
            p.video = Some(v);
            if at_first {
                p.fps = fps;
            }
        });
        self.view.fit = true;
        if info.audio.is_some() {
            let mut id = 0;
            self.history.edit("Add video sound", |p| {
                id = p.add_track("Video sound", TrackKind::Audio);
                p.move_track(id, 0);
            });
            self.pool.request(path);
            self.batches.push(Batch { paths: vec![path.into()], to: Place::Track { track: id, at: Time::ZERO, peak: false } });
        }
    }

    /// Places files whose loading has finished.
    fn settle(&mut self) {
        for b in std::mem::take(&mut self.batches) {
            if b.paths.iter().any(|p| self.pool.get(p).is_none() && self.pool.error(p).is_none()) {
                self.batches.push(b);
                continue;
            }
            let ready: Vec<(PathBuf, Arc<Source>)> = b.paths.iter().filter_map(|p| Some((p.clone(), self.pool.get(p)?.clone()))).collect();
            if ready.is_empty() {
                continue;
            }
            let credit: Vec<String> = ready.iter().map(|(p, _)| self.library.credit(p)).collect();
            let name = if ready.len() == 1 { "Add sound" } else { "Add sounds" };
            let new = self.history.edit(name, |p| {
                let media: Vec<Id> = ready
                    .iter()
                    .zip(credit)
                    .map(|((path, s), credit)| {
                        p.add_media(Media {
                            path: path.clone(),
                            name: path.file_stem().unwrap_or_default().to_string_lossy().to_string(),
                            len: Time::from_samples(s.pcm.len() as i64, s.pcm.rate),
                            channels: s.original_channels,
                            rate: s.original_rate,
                            hash: foley_media::file_hash(path).unwrap_or_default(),
                            credit,
                        })
                    })
                    .collect();
                match b.to {
                    Place::Bin => vec![],
                    Place::Track { track, at, peak } => {
                        let track = match p.track(track) {
                            Some(t) if t.kind == TrackKind::Audio => track,
                            _ => first_audio(p),
                        };
                        let early = if peak { Time::from_samples(ready[0].1.peak_at() as i64, RATE) } else { Time::ZERO };
                        p.place_all(track, &media, (at - early).max(Time::ZERO))
                    }
                    Place::NewTracks { at } => media
                        .iter()
                        .filter_map(|m| {
                            let name = p.media.get(m)?.name.clone();
                            let t = p.add_track(&name, TrackKind::Audio);
                            p.place(t, *m, at)
                        })
                        .collect(),
                    Place::Swap(clips) => {
                        for (c, m) in clips.iter().zip(media.iter().cycle()) {
                            let (len, name) = p.media.get(m).map(|m| (m.len, m.name.clone())).unwrap_or_default();
                            if let Some(c) = p.clip_mut(*c) {
                                (c.media, c.name, c.offset) = (*m, name, Time::ZERO);
                                c.len = len.scale(1.0 / c.speed).max(edit::SHORTEST);
                                c.fade_in.len = c.fade_in.len.min(c.len);
                                c.fade_out.len = c.fade_out.len.min(c.len - c.fade_in.len);
                            }
                        }
                        clips
                    }
                }
            });
            if !new.is_empty() {
                self.sel = new;
            }
            self.dirty = true;
        }
    }

    pub fn waiting(&self) -> usize {
        self.batches.iter().map(|b| b.paths.len()).sum()
    }

    /// Saves a sound that was made here, and brings it in.
    pub fn keep_sound(&mut self, name: &str, l: Vec<f32>, r: Vec<f32>, to: Place) {
        let dir = match self.path.as_ref().and_then(|p| p.parent()) {
            Some(d) => d.join("sounds"),
            None => data_dir().join("made"),
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return self.complain(e.to_string());
        }
        let file = (1..).map(|n| dir.join(format!("{name} {n}.wav"))).find(|p| !p.exists()).unwrap_or_default();
        if let Err(e) = foley_media::write(&file, &l, &r, RATE, foley_media::Format::Wav, foley_media::Quality::default()) {
            return self.complain(e.to_string());
        }
        self.pool.put(&file, Arc::new(Source::new(Pcm { rate: RATE, l, r: Some(r) }, RATE, 2)));
        self.import(vec![file], to);
    }

    // ---- Listening before using -------------------------------------------

    pub fn audition(&mut self, path: &Path) {
        if self.audition.as_ref().is_some_and(|a| a.path == path && (a.waiting || a.ctl.last.is_some_and(|r| r.playing))) {
            self.audition = None;
            return;
        }
        self.pool.request(path);
        let (player, mut ctl) = player(RATE);
        ctl.volume(loud(self.settings.volume));
        let player = Arc::new(Mutex::new(player));
        let id = self.output.as_ref().map(|o| o.info.id.clone());
        let output = if self.silent { None } else { Output::open(id.as_deref(), player.clone(), RATE, None).ok() };
        if self.playing {
            self.stop();
        }
        self.audition = Some(Audition { ctl, player, _output: output, path: path.into(), waiting: true });
        self.poll_audition();
    }
    pub fn auditioning(&self) -> Option<&Path> {
        self.audition.as_ref().map(|a| a.path.as_path())
    }
    pub fn stop_audition(&mut self) {
        self.audition = None;
    }

    fn poll_audition(&mut self) {
        let Some(a) = &mut self.audition else { return };
        if self.pool.error(&a.path).is_some() {
            let e = self.pool.error(&a.path).map(|e| e.to_string()).unwrap_or_default();
            self.audition = None;
            return self.complain(e);
        }
        if a.waiting
            && let Some(s) = self.pool.get(&a.path)
        {
            let mut p = Project::default();
            let len = Time::from_samples(s.pcm.len() as i64, RATE);
            let m = p.add_media(Media {
                path: a.path.clone(),
                name: String::new(),
                len,
                channels: 2,
                rate: RATE,
                hash: String::new(),
                credit: String::new(),
            });
            let t = p.tracks[0].id;
            p.place(t, m, Time::ZERO);
            let (g, _) = Builder::default().build(&p, &mut self.pool, true);
            a.ctl.send(g);
            a.ctl.play(0);
            a.waiting = false;
            if self.silent
                && let Ok(mut p) = a.player.lock()
            {
                p.fill(&mut [0.0; 256], 2, Duration::ZERO);
            }
        }
        let end = self.pool.get(&a.path).map_or(0, |s| s.pcm.len() as i64);
        if !a.waiting && a.ctl.heard().is_some_and(|(pos, _)| pos > end) {
            self.audition = None;
        }
    }

    // ---- Picture ----------------------------------------------------------

    fn poll_video(&mut self) {
        let want = self.project().video.clone();
        match (&want, &self.video) {
            (None, _) => self.video = None,
            (Some(w), Some(v)) if w.path == v.path => {}
            (Some(w), _) => {
                let wake = self.wake.clone();
                match video::Preview::open(&w.path, w.fps, w.len, move || wake()) {
                    Ok(preview) => self.video = Some(VideoState { preview, path: w.path.clone(), cuts: vec![], motion: vec![], seen: 0 }),
                    Err(e) => {
                        // Say it once, then carry on without a picture.
                        self.complain(e.to_string());
                        self.history.edit("Remove unreadable video", |p| p.video = None);
                    }
                }
            }
        }
        if let Some(v) = &mut self.video {
            let ready = v.preview.ready();
            if v.preview.is_done() && (v.motion.len() < ready) {
                let m = v.preview.motion();
                if m.len() > v.motion.len() {
                    v.cuts = video::cuts(&m);
                    v.motion = m;
                }
            }
            v.seen = ready;
        }
    }

    /// Starts comparing a new version of the video with the one in use.
    pub fn replace_video(&mut self, path: &Path) {
        let Some(old) = self.project().video.clone() else { return self.add_video(path) };
        let info = match video::probe(path) {
            Ok(i) => i,
            Err(e) => return self.complain(e.to_string()),
        };
        let Some((_, width, height)) = info.video else {
            return self.complain("This file has no picture.");
        };
        let signs = self.video.as_ref().map(|v| v.preview.signs()).unwrap_or_default();
        if signs.is_empty() {
            return self.toast("The current video is still being read. Try again in a moment.");
        }
        let wake = self.wake.clone();
        // Both are compared at the frame rate of the first one.
        match video::Preview::open(path, old.fps, info.len, move || wake()) {
            Ok(preview) => {
                let video = Video { path: path.into(), len: info.len, width, height, ..old };
                self.swap = Some(Swap { video, preview, old: signs, found: None });
                self.toast("Comparing the new video with the old one…");
            }
            Err(e) => self.complain(e.to_string()),
        }
    }

    fn poll_swap(&mut self) {
        let Some(s) = &mut self.swap else { return };
        if let Some(e) = s.preview.error() {
            self.swap = None;
            return self.complain(e);
        }
        if s.found.is_none() {
            let new = s.preview.signs();
            if !new.is_empty() {
                let (tx, rx) = channel();
                let (old, wake) = (std::mem::take(&mut s.old), self.wake.clone());
                std::thread::spawn(move || {
                    let _ = tx.send(video::follow(&old, &new));
                    wake();
                });
                s.found = Some(rx);
            }
            return;
        }
        let Some(map) = s.found.as_ref().and_then(|r| r.try_recv().ok()) else { return };
        let Some(s) = self.swap.take() else { return };
        self.follow_video(s.video, &map);
    }

    /// Moves every sound with the frame its loudest moment belongs to.
    fn follow_video(&mut self, new: Video, map: &[Option<usize>]) {
        let p = self.project().clone();
        let Some(old) = p.video.clone() else { return };
        let fps = old.fps;
        // The time a moment has moved to, or `None` when its picture is gone.
        let moved = |t: Time| -> Option<Time> {
            let f = fps.frame_at(t - old.start);
            match usize::try_from(f).ok().and_then(|f| map.get(f)) {
                Some(Some(g)) => Some(t + fps.at(*g as i64) - fps.at(f)),
                Some(None) => None,
                None => Some(t),
            }
        };
        let own = p.media.iter().find(|(_, m)| m.path == old.path).map(|(i, _)| *i);
        let (mut shifts, mut gone, mut stay) = (vec![], vec![], 0);
        for (_, c) in p.clips() {
            if Some(c.media) == own {
                continue;
            }
            // Music and backgrounds belong to the whole film, not to one moment.
            if c.len > Time::from_secs(10.0) {
                stay += 1;
                continue;
            }
            let at = self.clip_peak(c).unwrap_or(c.start);
            match moved(at) {
                Some(t) if t != at => shifts.push((c.id, t - at)),
                Some(_) => {}
                None => gone.push(c.id),
            }
        }
        let sound = own.map(|_| new.path.clone());
        let n = shifts.len();
        self.history.edit("Follow new video", |p| {
            p.video = Some(new.clone());
            for (id, d) in &shifts {
                p.each_clip(&[*id], |c| c.start = (c.start + *d).max(Time::ZERO));
            }
            p.each_clip(&gone, |c| c.mute = true);
            p.markers.retain_mut(|m| match moved(m.t) {
                Some(t) => {
                    m.t = t;
                    true
                }
                None => false,
            });
            for r in &mut p.regions {
                if let (Some(a), Some(b)) = (moved(r.start), moved(r.end)) {
                    (r.start, r.end) = (a.min(b), a.max(b));
                }
            }
            // The video's own sound is simply exchanged.
            if let Some(o) = own
                && let Some(m) = p.media.get_mut(&o)
            {
                let m = Arc::make_mut(m);
                (m.path, m.len) = (new.path.clone(), new.len);
                let ids: Vec<Id> = p.clips().filter(|(_, c)| c.media == o).map(|(_, c)| c.id).collect();
                p.each_clip(&ids, |c| c.len = c.len.min((new.len - c.offset).max(edit::SHORTEST)));
            }
        });
        if let Some(s) = sound {
            self.pool.request(&s);
        }
        self.dirty = true;
        let mut text = if n == 0 {
            "The new video is in. No sound had to move.".to_string()
        } else {
            format!("The new video is in, and {n} sounds moved with it.")
        };
        if stay > 0 {
            text += &format!(" {stay} long sounds stayed where they were.");
        }
        if !gone.is_empty() {
            text += &format!(" {} belong to pictures that are gone, so they are muted and selected.", gone.len());
            self.sel = gone;
        }
        self.toast(text);
    }

    /// The picture to show for the moment being heard.
    pub fn frame_index(&self) -> Option<usize> {
        let v = self.project().video.as_ref()?;
        let t = self.cursor - v.start;
        if t < Time::ZERO || t > v.len { None } else { Some(v.fps.frame_at(t).max(0) as usize) }
    }

    // ---- The whole mix ----------------------------------------------------

    fn poll_mix(&mut self) {
        if let Some((rx, _)) = &self.mix_job
            && let Ok(m) = rx.try_recv()
        {
            self.mix = m;
            self.mix_job = None;
        }
        let p = self.history.project().clone();
        let known = self.mixed.as_ref().is_some_and(|m| Arc::ptr_eq(m, &p));
        if known || self.history.is_dragging() || self.changed_at.elapsed() < Duration::from_millis(450) || self.pool.loading() > 0 {
            return;
        }
        if let Some((_, stop)) = self.mix_job.take() {
            stop.store(true, Relaxed);
        }
        self.mixed = Some(p.clone());
        if p.clips().next().is_none() {
            self.mix = Mix::default();
            return;
        }
        let job = prepare(&p, &mut self.pool, &Render { tail: false, ..Render::default() });
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stop2, wake) = (stop.clone(), self.wake.clone());
        self.mix_job = Some((rx, stop));
        std::thread::spawn(move || {
            let Some(r) = job.run(|_| !stop2.load(Relaxed)) else { return };
            let mono: Vec<f32> = r.l.iter().zip(&r.r).map(|(a, b)| if a.abs() > b.abs() { *a } else { *b }).collect();
            let mut over_time = vec![];
            if let Some(mut live) = loudness::Live::new(r.rate) {
                let step = r.rate as usize / 10;
                for (a, b) in r.l.chunks(step).zip(r.r.chunks(step)) {
                    live.add(&a.iter().zip(b).map(|(a, b)| [*a, *b]).collect::<Vec<_>>());
                    over_time.push(live.momentary.max(-70.0) as f32);
                }
            }
            let findings = crate::check::look(&r.l, &r.r, r.rate, r.loudness);
            let _ = tx.send(Mix { peaks: Some(Peaks::new(&mono, r.rate as f32)), loudness: r.loudness, over_time, findings });
            wake();
        });
    }

    // ---- Changes ----------------------------------------------------------

    /// Changes something while the mouse is held, or at once when it is not.
    /// Everything until the button is released becomes one undo step.
    pub fn live(&mut self, held: bool, name: &str, change: impl FnOnce(&mut Project)) {
        if held {
            self.drag_name = name.into();
            self.history.drag(change);
        } else {
            self.history.edit(name, change);
        }
    }

    /// Draws the window again, from any thread.
    pub fn waker(&self) -> Wake {
        self.wake.clone()
    }

    pub fn source(&self, c: &Clip) -> Option<&Arc<Source>> {
        self.pool.get(&self.project().media.get(&c.media)?.path)
    }

    /// The part of the source a clip uses, as one channel at the project's rate.
    fn heard_part(&self, c: &Clip) -> Option<Vec<f32>> {
        let s = self.source(c)?;
        let (a, b) = (c.offset.samples(RATE).max(0) as usize, (c.offset + c.len.scale(c.speed)).samples(RATE).max(0) as usize);
        let mut x = s.pcm.mono();
        if c.reverse {
            x.reverse();
        }
        let b = b.min(x.len());
        Some(x[a.min(b)..b].to_vec())
    }

    /// Times on the timeline where something starts inside a clip.
    pub fn clip_hits(&self, c: &Clip) -> Vec<Time> {
        let Some(s) = self.source(c) else { return vec![] };
        let len = s.pcm.len() as i64;
        let place = |h: usize| {
            let at = if c.reverse { len - h as i64 } else { h as i64 };
            c.start + (Time::from_samples(at, RATE) - c.offset).scale(1.0 / c.speed)
        };
        s.hits().iter().map(|h| place(*h)).filter(|t| c.contains(*t)).collect()
    }

    /// The loudest moment of a clip, on the timeline.
    pub fn clip_peak(&self, c: &Clip) -> Option<Time> {
        let x = self.heard_part(c)?;
        let at = x.iter().enumerate().fold((0, 0f32), |m, (i, v)| if v.abs() > m.1 { (i, v.abs()) } else { m }).0;
        Some(c.start + Time::from_samples(at as i64, RATE).scale(1.0 / c.speed))
    }

    fn need(&mut self, n: usize) -> bool {
        if self.sel.len() < n {
            self.toast(if n == 1 { "Select a clip first." } else { "Select more clips first." });
        }
        self.sel.len() >= n
    }

    /// Clips that a cut at the playhead should touch: the selected ones, or
    /// else those on the current track.
    fn under_cursor(&self) -> Vec<Id> {
        let p = self.project();
        let picked: Vec<Id> = self.sel.iter().copied().filter(|i| p.clip(*i).is_some_and(|c| c.contains(self.cursor))).collect();
        if picked.is_empty() { p.clips_at(self.cursor, Some(&[self.track])) } else { picked }
    }

    /// Edges and markers, for jumping between them.
    fn stops(&self) -> Vec<Time> {
        let p = self.project();
        let mut v: Vec<Time> =
            p.clips().flat_map(|(_, c)| [c.start, c.end()]).chain(p.markers.iter().map(|m| m.t)).chain([Time::ZERO]).collect();
        v.sort();
        v.dedup();
        v
    }

    pub fn run(&mut self, a: Action) {
        use Action::*;
        let (sel, at, frame) = (self.sel.clone(), self.cursor, self.project().fps.frame());
        let frames = |n: i64| Time(frame.0 * n);
        match a {
            New => self.safely(After::New),
            Open => self.safely(After::Open),
            Save => self.save(),
            SaveAs => self.pick_save(),
            Import => self.pick(|d| {
                let all: Vec<&str> = foley_media::AUDIO.iter().chain(foley_media::VIDEO).copied().collect();
                d.set_title("Import").add_filter("Sound and video", &all).add_filter("All files", &["*"]).pick_files().map(Picked::Import)
            }),
            Export => self.view.export = true,
            Collect => self.pick(|d| d.set_title("Collect into this folder").pick_folder().map(Picked::Collect)),
            Settings => self.view.settings ^= true,
            Quit => self.safely(After::Quit),
            Undo => {
                if let Some(n) = self.history.undo() {
                    self.toast(format!("Undid: {n}"));
                }
            }
            Redo => {
                if let Some(n) = self.history.redo() {
                    self.toast(format!("Did again: {n}"));
                }
            }
            Copy | Cut => {
                let p = self.project();
                let c: Vec<(usize, Clip)> = sel.iter().filter_map(|i| Some((p.find(*i)?.0, p.clip(*i)?.clone()))).collect();
                if !c.is_empty() {
                    self.clips = c;
                    if a == Cut {
                        self.history.edit("Cut", |p| p.delete(&sel));
                    }
                }
            }
            Paste => {
                if self.clips.is_empty() {
                    return self.toast("Nothing has been copied.");
                }
                let (clips, track) = (self.clips.clone(), self.track);
                self.sel = self.history.edit("Paste", |p| p.paste(&clips, track, at));
            }
            Duplicate => {
                if let Some((x, y)) = self.project().span(&sel) {
                    self.sel = self.history.edit("Duplicate", |p| p.duplicate(&sel, y - x));
                }
            }
            Delete => {
                if !self.view.delete_keys(&mut self.history) {
                    if sel.is_empty()
                        && let Some((t, x, _)) = self.view.gap
                    {
                        self.history.edit("Close gap", |p| p.close_gap(t, x));
                        self.view.gap = None;
                    }
                    self.history.edit("Delete", |p| p.delete(&sel));
                }
            }
            RippleDelete => self.history.edit("Ripple delete", |p| p.ripple_delete(&sel)),
            SelectAll => self.sel = self.project().clips().map(|(_, c)| c.id).collect(),
            SelectNone => {
                self.sel.clear();
                self.range = None;
                self.view.keys.clear();
                self.view.gap = None;
                self.stop_audition();
            }
            Palette => self.view.palette ^= true,

            Split | SplitAll => {
                let ids = if a == SplitAll { self.project().clips_at(at, None) } else { self.under_cursor() };
                let new = self.history.edit("Split", |p| p.split(&ids, at));
                if !new.is_empty() {
                    self.sel = new;
                }
            }
            TrimStart | TrimEnd => {
                let ids = self.under_cursor();
                self.history.edit("Trim to playhead", |p| {
                    for i in ids {
                        if let Some((s, e)) = p.span(&[i]) {
                            if a == TrimStart { p.trim_start(&[i], at - s) } else { p.trim_end(&[i], at - e) }
                        }
                    }
                });
            }
            NudgeLeft => self.history.edit("Nudge", |p| p.move_clips(&sel, frames(-1), 0)),
            NudgeRight => self.history.edit("Nudge", |p| p.move_clips(&sel, frames(1), 0)),
            NudgeLeftTen => self.history.edit("Nudge", |p| p.move_clips(&sel, frames(-10), 0)),
            NudgeRightTen => self.history.edit("Nudge", |p| p.move_clips(&sel, frames(10), 0)),
            ToPlayhead => {
                if let Some((s, _)) = self.project().span(&sel) {
                    self.history.edit("Move to playhead", |p| p.move_clips(&sel, at - s, 0));
                }
            }
            PeakToPlayhead => {
                if !self.need(1) {
                    return;
                }
                let peak = sel.first().and_then(|i| self.clip_peak(self.project().clip(*i)?));
                if let Some(t) = peak {
                    self.history.edit("Move hit to playhead", |p| p.move_clips(&sel, at - t, 0));
                }
            }
            MuteClip => {
                let on = sel.iter().any(|i| self.project().clip(*i).is_some_and(|c| !c.mute));
                self.history.edit(if on { "Mute clips" } else { "Unmute clips" }, |p| p.each_clip(&sel, |c| c.mute = on));
            }
            Crossfade => self.crossfade(),
            FadeIn | FadeOut => {
                let ids = self.under_cursor();
                self.history.edit("Fade to playhead", |p| {
                    for i in ids {
                        if let Some((s, e)) = p.span(&[i]) {
                            p.set_fade(i, a == FadeIn, if a == FadeIn { at - s } else { e - at });
                        }
                    }
                });
            }
            NoFades => self.history.edit("Remove fades", |p| p.each_clip(&sel, |c| (c.fade_in, c.fade_out) = Default::default())),
            LineKey => {
                let ids = self.under_cursor();
                self.history.edit("Add volume point", |p| {
                    p.each_clip(&ids, |c| {
                        let v = c.line_db(at);
                        c.volume.insert(at - c.start, v);
                    })
                });
            }
            ClearLine => self.history.edit("Clear volume line", |p| p.each_clip(&sel, |c| c.volume.keys.clear())),
            GainUp | GainDown => {
                let d = if a == GainUp { 1.0 } else { -1.0 };
                self.history.edit("Clip gain", |p| p.each_clip(&sel, |c| c.gain_db = (c.gain_db + d).clamp(-60.0, 24.0)));
            }
            Normalize => {
                if !self.need(1) {
                    return;
                }
                let gains: Vec<(Id, f32)> = sel
                    .iter()
                    .filter_map(|i| {
                        let x = self.heard_part(self.project().clip(*i)?)?;
                        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
                        if peak > 1e-5 { Some((*i, -1.0 - gain_to_db(peak))) } else { None }
                    })
                    .collect();
                self.history.edit("Normalize", |p| gains.iter().for_each(|(i, g)| p.each_clip(&[*i], |c| c.gain_db = g.min(40.0))));
            }
            MatchLoudness => {
                if !self.need(2) {
                    return;
                }
                let loud: Vec<(Id, f32)> = sel
                    .iter()
                    .filter_map(|i| {
                        let mut x = self.heard_part(self.project().clip(*i)?)?;
                        // Loudness needs 0.4 s, so short sounds are measured several times over.
                        while !x.is_empty() && x.len() < RATE as usize {
                            x.extend_from_within(..);
                        }
                        let l = loudness::measure(&x, &x, RATE)?.integrated as f32;
                        if l.is_finite() { Some((*i, l)) } else { None }
                    })
                    .collect();
                let mut order: Vec<f32> = loud.iter().map(|l| l.1 + self.project().clip(l.0).map_or(0.0, |c| c.gain_db)).collect();
                order.sort_by(f32::total_cmp);
                if let Some(mid) = order.get(order.len() / 2).copied() {
                    self.history.edit("Match loudness", |p| {
                        loud.iter().for_each(|(i, l)| p.each_clip(&[*i], |c| c.gain_db = (mid - l).clamp(-40.0, 40.0)))
                    });
                }
            }
            Reverse => self.history.edit("Reverse", |p| p.reverse(&sel)),
            Loop => {
                let on = sel.iter().any(|i| self.project().clip(*i).is_some_and(|c| !c.looped));
                self.history.edit("Repeat sound", |p| p.each_clip(&sel, |c| c.looped = on));
                if on && !sel.is_empty() {
                    self.toast("Drag the end of the clip to repeat its sound.");
                }
            }
            KeepPitch => {
                let on = sel.iter().any(|i| self.project().clip(*i).is_some_and(|c| !c.keep_pitch));
                self.history.edit("Keep pitch", |p| p.each_clip(&sel, |c| c.keep_pitch = on));
            }
            ResetSpeed => self.history.edit("Reset speed", |p| {
                for i in &sel {
                    p.set_speed(*i, 1.0);
                    p.each_clip(&[*i], |c| c.pitch = 0.0);
                }
            }),
            Variation => {
                if !self.need(1) {
                    return;
                }
                self.seed += 1;
                let mut r = foley_dsp::Rng::new(self.seed * 7919);
                self.history.edit("Variation", |p| {
                    for i in &sel {
                        p.set_speed(*i, (r.both() as f64 * 0.09).exp2());
                        let g = r.both() * 1.2;
                        p.each_clip(&[*i], |c| {
                            // A new shift each time, not one on top of the other.
                            c.pitch = (r.both() * 70.0).round() / 100.0;
                            c.gain_db = (c.gain_db.round() + g).clamp(-60.0, 24.0);
                        });
                    }
                });
            }
            Similar => self.swap_similar(),
            Group => self.history.edit("Group", |p| p.group(&sel)),
            Ungroup => self.history.edit("Ungroup", |p| p.ungroup(&sel)),
            CloseGaps => {
                let t = self.track;
                self.history.edit("Close gaps", |p| p.close_all_gaps(t));
            }
            RemoveSilence => self.remove_silence(),
            SplitHits => {
                let cuts: Vec<(Id, Vec<Time>)> = sel.iter().filter_map(|i| Some((*i, self.clip_hits(self.project().clip(*i)?)))).collect();
                let n = self.history.edit("Split at hits", |p| {
                    // From the end, so the first part keeps its id.
                    cuts.iter().map(|(i, l)| l.iter().rev().map(|t| p.split(&[*i], *t).len()).sum::<usize>()).sum::<usize>()
                });
                self.toast(format!("{n} cuts"));
            }
            Bounce => self.bounce(),
            Merge => self.merge(),
            CopyEffects => {
                self.effects = self.project().rack(self.rack()).cloned().unwrap_or_default();
                self.toast(format!("Copied {} effects", self.effects.len()));
            }
            PasteEffects => {
                let list = self.effects.clone();
                let to: Vec<Rack> =
                    if sel.is_empty() { vec![Rack::Track(self.track)] } else { sel.iter().map(|i| Rack::Clip(*i)).collect() };
                self.history.edit("Paste effects", |p| to.iter().for_each(|r| p.paste_effects(*r, &list)));
            }
            Duck => self.duck(-10.0),

            AddTrack | AddBus => {
                let (stem, kind) = if a == AddTrack { ("Track", TrackKind::Audio) } else { ("Bus", TrackKind::Bus) };
                self.track = self.history.edit(a.name(), |p| p.add_track(&p.free_name(stem), kind));
            }
            DuplicateTrack => {
                let t = self.track;
                if let Some(n) = self.history.edit("Duplicate track", |p| p.duplicate_track(t)) {
                    self.track = n;
                }
            }
            DeleteTrack => {
                let t = self.track;
                self.history.edit("Delete track", |p| p.remove_track(t));
            }
            MuteTrack => self.toggle_track("Mute track", |t| t.mute ^= true),
            SoloTrack => self.toggle_track("Solo track", |t| t.solo ^= true),
            TrackUp | TrackDown => {
                let list: Vec<Id> = self.project().tracks.iter().map(|t| t.id).collect();
                if let Some(i) = list.iter().position(|t| *t == self.track) {
                    let j = if a == TrackUp { i.saturating_sub(1) } else { (i + 1).min(list.len() - 1) };
                    self.track = list[j];
                }
            }
            ShowLanes => {
                let t = self.track;
                self.view.toggle_lanes(t);
            }

            PlayPause => self.toggle(),
            PlayRange => {
                let span = self.range.or(self.project().span(&sel)).or(self.project().loop_range);
                match span {
                    Some((x, y)) => {
                        self.speed = 1.0;
                        self.play_from(x);
                        self.stop_at = Some(y);
                    }
                    None => self.toggle(),
                }
            }
            PlayAround => {
                self.speed = 1.0;
                self.play_from((at - Time::from_secs(1.0)).max(Time::ZERO));
                self.began = at;
                self.stop_at = Some(at + Time::from_secs(1.0));
            }
            Home => self.go_to(Time::ZERO),
            End => self.go_to(self.project().end()),
            FrameLeft | FrameRight | TenLeft | TenRight => {
                let n = match a {
                    FrameLeft => -1,
                    FrameRight => 1,
                    TenLeft => -10,
                    _ => 10,
                };
                let fps = self.project().fps;
                let t = fps.at((fps.frame_at(at + Time(100)) + n).max(0));
                if self.playing { self.go_to(t) } else { self.scrub_to(t) }
            }
            PrevEdit => {
                if let Some(t) = self.stops().into_iter().rfind(|t| *t < at - Time(2)) {
                    self.go_to(t);
                }
            }
            NextEdit => {
                if let Some(t) = self.stops().into_iter().find(|t| *t > at + Time(2)) {
                    self.go_to(t);
                }
            }
            Metronome => {
                self.metronome ^= true;
                self.dirty = true;
            }
            TapTempo => self.tap(),
            Record => self.record(),
            MeasureDelay => self.measure_delay(),
            ShuttleBack => self.shuttle(-1.0),
            ShuttleOn => self.shuttle(1.0),
            ShuttleStop => self.stop(),
            LoopToggle => {
                let span = self.range.or(self.project().span(&sel)).unwrap_or((Time::ZERO, self.project().end()));
                self.history.edit("Loop", |p| {
                    p.looping ^= true;
                    if p.looping && p.loop_range.is_none() && span.1 > span.0 {
                        p.loop_range = Some(span);
                    }
                });
            }
            LoopSelection => {
                if let Some(r) = self.range.or(self.project().span(&sel)) {
                    self.history.edit("Loop selection", |p| (p.loop_range, p.looping) = (Some(r), true));
                }
            }
            LoopIn => self.history.edit("Loop start", |p| {
                let b = p.loop_range.map_or(p.end(), |r| r.1);
                p.loop_range = Some((at, if b > at { b } else { at + Time::from_secs(1.0) }));
            }),
            LoopOut => self.history.edit("Loop end", |p| {
                let a = p.loop_range.map_or(Time::ZERO, |r| r.0);
                p.loop_range = Some((if a < at { a } else { Time::ZERO }, at.max(Time(1))));
            }),

            AddMarker => {
                self.history.edit("Add marker", |p| p.add_marker(at, ""));
            }
            AddRegion => match self.range.or(self.project().span(&sel)) {
                Some((x, y)) => {
                    self.history.edit("Add region", |p| p.add_region(x, y, ""));
                }
                None => self.toast("Select a range or some clips first."),
            },
            CutsToMarkers => {
                let Some((v, cuts)) = self.project().video.clone().zip(self.video.as_ref().map(|v| v.cuts.clone())) else {
                    return self.toast("Add a video first.");
                };
                self.history.edit("Mark cuts", |p| {
                    cuts.iter().for_each(|c| {
                        p.add_marker(v.start + v.fps.at(*c as i64), "Cut");
                    })
                });
                self.toast(format!("Marked {} cuts", cuts.len()));
            }
            ReplaceVideo => self
                .pick(|d| d.set_title("New version of the video").add_filter("Video", foley_media::VIDEO).pick_file().map(Picked::Video)),
            Draft => self.draft(),
            HitsToMarkers => {
                if !self.need(1) {
                    return;
                }
                let hits: Vec<Time> = sel.iter().filter_map(|i| self.project().clip(*i)).flat_map(|c| self.clip_hits(c)).collect();
                self.history.edit("Mark hits", |p| {
                    hits.iter().for_each(|t| {
                        p.add_marker(*t, "");
                    })
                });
                self.toast(format!("Marked {} hits", hits.len()));
            }
            FindTempo => {
                if !self.need(1) {
                    return;
                }
                let found = sel.first().and_then(|i| {
                    let c = self.project().clip(*i)?;
                    let (bpm, first) = analysis::tempo(&self.heard_part(c)?, RATE as f32)?;
                    Some((bpm / c.speed.recip(), c.start + Time::from_secs(first / c.speed)))
                });
                match found {
                    Some((bpm, first)) => {
                        self.history.edit("Set tempo", |p| (p.tempo.bpm, p.tempo.offset) = (bpm, first));
                        self.settings.snap_beats = true;
                        self.toast(format!("{bpm:.1} beats per minute. Snapping to beats is on."));
                    }
                    None => self.toast("No steady beat was found."),
                }
            }
            ClearMarkers => self.history.edit("Remove markers", |p| {
                p.markers.clear();
                p.regions.clear();
            }),

            ToolSelect => self.tool = Tool::Select,
            ToolRipple => self.tool = Tool::Ripple,
            ToolRoll => self.tool = Tool::Roll,
            ToolRazor => self.tool = Tool::Razor,
            ToolSlip => self.tool = Tool::Slip,
            ToolSlide => self.tool = Tool::Slide,
            ToolStretch => self.tool = Tool::Stretch,
            ToolPen => self.tool = Tool::Pen,
            ToolRange => self.tool = Tool::Range,
            ToolHand => self.tool = Tool::Hand,

            ZoomIn => self.view.zoom(1.5, None, at),
            ZoomOut => self.view.zoom(1.0 / 1.5, None, at),
            ZoomFit => self.view.fit = true,
            ZoomSelection => {
                if let Some(r) = self.range.or(self.project().span(&sel)) {
                    self.view.show_range(r.0, r.1);
                }
            }
            Snap => self.settings.snap ^= true,
            Spectrogram => self.settings.spectrum ^= true,
            Follow => {
                use crate::settings::Follow as F;
                self.settings.follow = match self.settings.follow {
                    F::Page => F::Smooth,
                    F::Smooth => F::Off,
                    F::Off => F::Page,
                };
                let name = match self.settings.follow {
                    F::Page => "turns the page",
                    F::Smooth => "stays in the middle",
                    F::Off => "is not followed",
                };
                self.toast(format!("The playhead {name}."));
            }
            ShowMixer => self.settings.show_mixer ^= true,
            ShowVideo => self.settings.show_video ^= true,
            ShowLeft => self.settings.show_left ^= true,
            ShowRight => self.settings.show_right ^= true,
            History => self.view.history ^= true,
            VideoWindow => self.view.video_window ^= true,
            Fullscreen => self.view.fullscreen ^= true,
            Shortcuts => self.view.shortcuts ^= true,
            Sample => self.safely(After::Sample),
            About => self.view.about ^= true,
        }
    }

    fn toggle_track(&mut self, name: &str, f: impl FnOnce(&mut Track)) {
        let t = self.track;
        self.history.edit(name, |p| p.track_mut(t).map(f));
    }

    /// The rack shown in the inspector.
    pub fn rack(&self) -> Rack {
        match self.sel.first() {
            Some(c) if !self.view.rack_of_track => Rack::Clip(*c),
            _ => Rack::Track(self.track),
        }
    }

    fn crossfade(&mut self) {
        let p = self.project().clone();
        let len = Time::from_ms(120.0);
        let mut pairs: Vec<(Id, Id)> = vec![];
        for t in &p.tracks {
            let mut c: Vec<&Arc<Clip>> = t.clips.iter().collect();
            c.sort_by_key(|c| c.start);
            for w in c.windows(2) {
                let near = (w[1].start - w[0].end()).abs() < Time::from_ms(2.0);
                let wanted = self.sel.contains(&w[0].id)
                    || (self.sel.is_empty() && t.id == self.track && (w[1].start - self.cursor).abs() < Time::from_secs(1.0));
                if near && wanted {
                    pairs.push((w[0].id, w[1].id));
                }
            }
        }
        if pairs.is_empty() {
            return self.toast("Select a clip that touches the next one.");
        }
        self.history.edit("Crossfade", |p| pairs.iter().for_each(|(a, b)| p.crossfade(*a, *b, len)));
    }

    fn remove_silence(&mut self) {
        if !self.need(1) {
            return;
        }
        let mut cuts: Vec<(Id, Vec<(Time, Time)>)> = vec![];
        for i in &self.sel {
            let Some(c) = self.project().clip(*i) else { continue };
            let Some(x) = self.heard_part(c) else { continue };
            let pad = Time::from_ms(40.0);
            let at = |n: usize| c.start + Time::from_samples(n as i64, RATE).scale(1.0 / c.speed);
            let list = analysis::silences(&x, RATE as f32, -48.0, 0.25)
                .into_iter()
                .map(|(a, b)| (if a == 0 { c.start } else { at(a) + pad }, if b >= x.len() { c.end() } else { at(b) - pad }));
            cuts.push((*i, list.filter(|(a, b)| *b - *a > Time::from_ms(60.0)).collect()));
        }
        let n: usize = cuts.iter().map(|c| c.1.len()).sum();
        self.history.edit("Remove silence", |p| {
            for (id, list) in &cuts {
                for (a, b) in list.iter().rev() {
                    let (s, e) = p.span(&[*id]).unwrap_or_default();
                    if *a <= s && *b >= e {
                        p.delete(&[*id]);
                    } else if *a <= s {
                        p.trim_start(&[*id], *b - s);
                    } else {
                        // What follows the silence becomes its own clip.
                        let right = p.split(&[*id], *a);
                        if *b >= e { p.delete(&right) } else { p.trim_start(&right, *b - *a) }
                    }
                }
            }
        });
        self.toast(if n == 0 {
            "No silence was found.".into()
        } else {
            format!("Removed {n} silent parts. Close the gaps from the Clip menu.")
        });
    }

    /// Lowers long sounds while the selected clips play.
    fn duck(&mut self, depth: f32) {
        if !self.need(1) {
            return;
        }
        let p = self.project().clone();
        let mut spans: Vec<(Time, Time)> = self.sel.iter().filter_map(|i| p.span(&[*i])).collect();
        spans.sort();
        let (before, after) = (Time::from_ms(180.0), Time::from_ms(450.0));
        // Short pauses stay down, or the music would pump.
        let mut joined: Vec<(Time, Time)> = vec![];
        for s in spans {
            match joined.last_mut() {
                Some(l) if s.0 - l.1 < before + after + Time::from_ms(300.0) => l.1 = l.1.max(s.1),
                _ => joined.push(s),
            }
        }
        let long: Vec<Id> = p
            .clips()
            .filter(|(_, c)| {
                !self.sel.contains(&c.id) && c.len > Time::from_secs(4.0) && joined.iter().any(|(a, b)| c.start < *b && c.end() > *a)
            })
            .map(|(_, c)| c.id)
            .collect();
        if long.is_empty() {
            return self.toast("No longer sound plays under the selection.");
        }
        self.history.edit("Duck", |p| {
            p.each_clip(&long, |c| {
                for (a, b) in &joined {
                    let (len, start) = (c.len, c.start);
                    let at = |t: Time| Time((t - start).0.clamp(0, len.0));
                    let (t0, t1, t2, t3) = (at(*a - before), at(*a), at(*b), at(*b + after));
                    let (v0, v3) = (c.volume.at(t0).unwrap_or(0.0), c.volume.at(t3).unwrap_or(0.0));
                    c.volume.keys.retain(|k| k.t < t0 || k.t > t3);
                    c.volume.insert(t0, v0);
                    c.volume.insert(t1, v0 + depth);
                    c.volume.insert(t2, v0 + depth);
                    c.volume.insert(t3, v3);
                }
            })
        });
        self.toast(format!("Lowered {} clips by {} dB. Drag the points to adjust.", long.len(), -depth));
    }

    /// Writes sound into a new file beside the project, and lists it as media.
    fn new_file(&mut self, dir: &Path, name: &str, l: Vec<f32>, r: Vec<f32>) -> Result<(PathBuf, Media), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let name: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).take(80).collect();
        let file = (1..).map(|n| dir.join(format!("{name} {n}.wav"))).find(|p| !p.exists()).unwrap_or_default();
        // Full precision, so that nothing is lost by rendering twice.
        let q = foley_media::Quality { bits: 32, ..Default::default() };
        foley_media::write(&file, &l, &r, RATE, foley_media::Format::Wav, q).map_err(|e| e.to_string())?;
        let len = Time::from_samples(l.len() as i64, RATE);
        let hash = foley_media::file_hash(&file).unwrap_or_default();
        self.pool.put(&file, Arc::new(Source::new(Pcm { rate: RATE, l, r: Some(r) }, RATE, 2)));
        Ok((file.clone(), Media { path: file, name, len, channels: 2, rate: RATE, hash, credit: String::new() }))
    }

    fn sound_dir(&self) -> PathBuf {
        self.path.as_ref().and_then(|p| p.parent()).map_or(data_dir().join("made"), |d| d.join("sounds"))
    }

    /// Replaces clips by files that already contain their effects, speed and
    /// pitch. Undo brings the originals back.
    fn bounce(&mut self) {
        if !self.need(1) {
            return;
        }
        let (dir, p) = (self.sound_dir(), self.project().clone());
        let mut done = vec![];
        for id in self.sel.clone() {
            match self.render_clip(&p, id, &dir) {
                Ok(m) => done.push((id, m)),
                Err(e) => return self.complain(e),
            }
        }
        self.history.edit("Render clips", |p| done.into_iter().for_each(|(id, m)| use_file(p, id, m)));
        self.dirty = true;
        self.toast("Rendered. Undo brings the original back.");
    }

    fn render_clip(&mut self, p: &Project, id: Id, dir: &Path) -> Result<Media, String> {
        // Asking once starts any stretching, which then has to finish.
        let _ = foley_engine::prepare_clip(p, &mut self.pool, id);
        self.pool.wait();
        let job = foley_engine::prepare_clip(p, &mut self.pool, id).ok_or("The clip is gone")?;
        if let Some(m) = job.missing.first() {
            return Err(format!("{} is missing", m.0.display()));
        }
        let r = job.run(|_| true).ok_or("Stopped")?;
        let name = p.clip(id).map(|c| c.name.clone()).unwrap_or_default();
        Ok(self.new_file(dir, &name, r.l, r.r)?.1)
    }

    /// Mixes the selected clips into one, as they sound now without the
    /// effects of their tracks.
    fn merge(&mut self) {
        if !self.need(2) {
            return;
        }
        let (sel, mut p) = (self.sel.clone(), (**self.project()).clone());
        let Some((a, b)) = p.span(&sel) else { return };
        for t in &mut p.tracks {
            let t = Arc::make_mut(t);
            t.clips.retain(|c| sel.contains(&c.id));
            (t.effects, t.lanes, t.sends) = Default::default();
            (t.gain_db, t.pan, t.width, t.mute, t.solo, t.output) = (0.0, 0.0, 1.0, false, false, MASTER);
        }
        let o = Render { range: Some((a, b)), skip_master: true, ..Render::default() };
        let Some(r) = foley_engine::render(&p, &mut self.pool, &o, |_| true) else { return };
        let name = p.clip(sel[0]).map(|c| c.name.clone()).unwrap_or_default();
        let dir = self.sound_dir();
        match self.new_file(&dir, &format!("{name} merged"), r.l, r.r) {
            Ok((_, m)) => {
                let new = self.history.edit("Merge clips", |p| {
                    let track = p.find(sel[0]).map(|(t, _)| p.tracks[t].id)?;
                    p.delete(&sel);
                    let m = p.add_media(m);
                    p.place(track, m, a)
                });
                self.sel = new.into_iter().collect();
                self.dirty = true;
            }
            Err(e) => self.complain(e),
        }
    }

    /// A copy of the project in which every clip simply plays a file, as other
    /// apps need it. New files go into `dir`.
    pub fn flatten(&mut self, dir: &Path) -> Result<Project, String> {
        let p = self.project().clone();
        let mut out = (*p).clone();
        for (_, c) in p.clips().filter(|(_, c)| !c.mute) {
            let plain = c.speed == 1.0 && c.pitch == 0.0 && !c.reverse && !c.looped && c.effects.iter().all(|e| !e.on);
            if !plain {
                let m = self.render_clip(&p, c.id, dir)?;
                use_file(&mut out, c.id, m);
            }
        }
        Ok(out)
    }

    /// Proposes sounds for what happens in the video: impacts on cuts, whooshes
    /// on movement, small sounds on small things. Everything lands on its own
    /// tracks, ready to be changed or thrown away.
    fn draft(&mut self) {
        use foley_dsp::synth::{self, Recipe, Sound};
        use foley_media::video::{Event, events};
        let Some((v, st)) = self.project().video.clone().zip(self.video.as_ref()) else {
            return self.toast("Add a video first.");
        };
        if st.motion.is_empty() {
            return self.toast("The picture is still being read. Try again in a moment.");
        }
        let list = events(&st.motion, &st.cuts, v.fps.fps());
        if list.is_empty() {
            return self.toast("Nothing in this video moves enough to suggest a sound.");
        }
        let at = |f: usize| v.start + v.fps.at(f as i64);
        let mut plan: Vec<(usize, Time, f32, Recipe)> = vec![];
        self.seed += 1;
        let mut rng = foley_dsp::Rng::new(self.seed * 104_729);
        let mut small = 0;
        for (i, e) in list.iter().enumerate() {
            let seed = self.seed * 1000 + i as u64;
            // Slightly different every time, like a hand would do it.
            let mut near = |x: f32, by: f32| (x + rng.both() * by).clamp(0.02, 0.98);
            match *e {
                Event::Cut { frame } => {
                    let r = Sound::Impact.recipe();
                    plan.push((1, at(frame), -5.0, Recipe { seed, pitch: near(r.pitch, 0.06), bright: near(r.bright, 0.15), ..r }));
                }
                Event::Move { from, top, to, size } => {
                    let (a, z) = (at(from), at(to));
                    let secs = ((z - a).secs() as f32 * 1.15).clamp(0.25, 4.0);
                    let peak = ((at(top) - a).secs() as f32 * 1.0 / secs + 0.05).clamp(0.12, 0.9);
                    let kind = if secs > 1.6 && peak > 0.7 {
                        Sound::Riser
                    } else if size > 0.75 {
                        Sound::Heavy
                    } else if secs < 0.5 {
                        Sound::Swish
                    } else {
                        Sound::Whoosh
                    };
                    let r = kind.recipe();
                    let peak = if kind == Sound::Riser { 1.0 } else { peak };
                    let start =
                        if kind == Sound::Riser { at(top) - Time::from_secs(secs as f64) } else { a - Time::from_secs(secs as f64 * 0.05) };
                    plan.push((
                        0,
                        start.max(Time::ZERO),
                        -14.0 + 10.0 * size,
                        Recipe { seed, secs, peak, pitch: near(r.pitch, 0.08), bright: near(r.bright, 0.12), ..r },
                    ));
                }
                Event::Blip { frame, size } => {
                    let kind = [Sound::Pop, Sound::Click, Sound::Bubble][small % 3];
                    small += 1;
                    let r = kind.recipe();
                    plan.push((2, at(frame), -16.0 + 8.0 * size, Recipe { seed, pitch: near(r.pitch, 0.1), ..r }));
                }
            }
        }
        let dir = self.sound_dir().join("draft");
        let mut made: Vec<(usize, Time, f32, Media)> = vec![];
        for (row, t, db, r) in plan {
            let (l, rr) = synth::make(&r, RATE);
            match self.new_file(&dir, r.kind.name(), l, rr) {
                Ok((_, m)) => made.push((row, t, db, m)),
                Err(e) => return self.complain(e),
            }
        }
        let n = made.len();
        self.sel = self.history.edit("Draft sounds", |p| {
            let mut rows = [None; 3];
            let mut new = vec![];
            for (row, t, db, m) in made {
                let track =
                    *rows[row].get_or_insert_with(|| p.add_track(["Draft movement", "Draft hits", "Draft details"][row], TrackKind::Audio));
                let m = p.add_media(m);
                if let Some(c) = p.place(track, m, t) {
                    p.each_clip(&[c], |c| c.gain_db = db);
                    new.push(c);
                }
            }
            new
        });
        self.dirty = true;
        self.toast(format!("Drafted {n} sounds on their own tracks. Undo removes them all."));
    }

    fn swap_similar(&mut self) {
        if !self.need(1) {
            return;
        }
        let Some(path) =
            self.sel.first().and_then(|i| self.project().clip(*i)).and_then(|c| self.project().media.get(&c.media)).map(|m| m.path.clone())
        else {
            return;
        };
        let Some(f) = self.pool.get(&path).map(|s| s.features) else { return };
        match self.library.similar(&path, &f) {
            Some(next) => self.import(vec![next], Place::Swap(self.sel.clone())),
            None => self.toast("Add a sound folder first, on the left under Sounds."),
        }
    }
}

/// Half way on the slider sounds about half as loud, as in system volume controls.
fn loud(slider: f32) -> f32 {
    slider.clamp(0.0, 1.0).powi(3)
}

/// Lets a clip play a file from its beginning, without any processing.
fn use_file(p: &mut Project, id: Id, m: Media) {
    let len = m.len;
    let m = p.add_media(m);
    p.each_clip(&[id], |c| {
        (c.media, c.offset, c.speed, c.pitch) = (m, Time::ZERO, 1.0, 0.0);
        (c.keep_pitch, c.reverse, c.looped) = (false, false, false);
        c.effects.clear();
        // Room for reverb and echoes that go on after the old end.
        c.len = len;
    });
}

fn first_audio(p: &mut Project) -> Id {
    match p.tracks.iter().find(|t| t.kind == TrackKind::Audio) {
        Some(t) => t.id,
        None => p.add_track("Track 1", TrackKind::Audio),
    }
}

fn auto_path() -> PathBuf {
    state_dir().join("autosave").join(format!("{}.foley", std::process::id()))
}
