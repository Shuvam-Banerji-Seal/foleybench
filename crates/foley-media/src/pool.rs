//! Loaded sounds, shared by everything that needs them, and loading in the
//! background.

use crate::{MediaError, decode};
use foley_dsp::{
    analysis::{Features, Peaks, Picture, features, hits},
    resample::resample,
    stretch,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{Receiver, Sender, channel},
    },
};

/// Samples at the project's rate. Mono sounds are stored once.
pub struct Pcm {
    pub rate: u32,
    pub l: Vec<f32>,
    pub r: Option<Vec<f32>>,
}

impl Pcm {
    pub fn right(&self) -> &[f32] {
        self.r.as_deref().unwrap_or(&self.l)
    }
    pub fn len(&self) -> usize {
        self.l.len()
    }
    pub fn is_empty(&self) -> bool {
        self.l.is_empty()
    }
    pub fn channels(&self) -> u32 {
        if self.r.is_some() { 2 } else { 1 }
    }
    pub fn mono(&self) -> Vec<f32> {
        match &self.r {
            Some(r) => self.l.iter().zip(r).map(|(a, b)| (a + b) * 0.5).collect(),
            None => self.l.clone(),
        }
    }
}

/// A sound and what is known about it.
pub struct Source {
    pub pcm: Pcm,
    /// Left and right, or one for mono.
    pub peaks: Vec<Peaks>,
    pub features: Features,
    pub original_rate: u32,
    pub original_channels: u32,
    hits: OnceLock<Vec<usize>>,
    picture: OnceLock<Picture>,
    drawing: std::sync::atomic::AtomicBool,
}

impl Source {
    pub fn new(pcm: Pcm, original_rate: u32, original_channels: u32) -> Self {
        let rate = pcm.rate as f32;
        let mut peaks = vec![Peaks::new(&pcm.l, rate)];
        if let Some(r) = &pcm.r {
            peaks.push(Peaks::new(r, rate));
        }
        let features = features(&pcm.l, rate);
        Source {
            pcm,
            peaks,
            features,
            original_rate,
            original_channels,
            hits: OnceLock::new(),
            picture: OnceLock::new(),
            drawing: Default::default(),
        }
    }

    pub fn load(path: &Path, rate: u32) -> Result<Self, MediaError> {
        let raw = decode(path)?;
        let count = raw.ch.len() as u32;
        let mut ch = fold(raw.ch);
        if ch.first().is_none_or(|c| c.is_empty()) {
            return Err(MediaError::NoSound(path.into()));
        }
        // One broken value would spread through every filter behind it.
        for v in ch.iter_mut().flatten() {
            if !v.is_finite() {
                *v = 0.0;
            }
        }
        if raw.rate != rate {
            ch = ch.iter().map(|c| resample(c, rate as f64 / raw.rate as f64)).collect();
        }
        // Files with two equal channels are common, and only need storing once.
        let r = if ch.len() > 1 { ch.pop().filter(|r| *r != ch[0]) } else { None };
        Ok(Source::new(Pcm { rate, l: ch.swap_remove(0), r }, raw.rate, count))
    }

    /// Where something starts, found the first time it is asked for.
    pub fn hits(&self) -> &[usize] {
        self.hits.get_or_init(|| hits(&self.pcm.mono(), self.pcm.rate as f32, 0.55))
    }

    /// The spectrogram. The first call starts drawing it in the background and
    /// returns nothing; `done` is called when it is there.
    pub fn picture(self: &Arc<Self>, done: impl FnOnce() + Send + 'static) -> Option<&Picture> {
        if let Some(p) = self.picture.get() {
            return Some(p);
        }
        if !self.drawing.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let me = self.clone();
            std::thread::spawn(move || {
                me.picture.get_or_init(|| Picture::new(&me.pcm.mono(), me.pcm.rate as f32));
                done();
            });
        }
        None
    }

    /// The loudest moment, in samples.
    pub fn peak_at(&self) -> usize {
        (self.features.peak_at as f64 * self.pcm.len() as f64) as usize
    }

    /// The same sound at another speed, pitch or direction.
    pub fn vary(&self, v: &Variant) -> Source {
        let speed = v.speed();
        let right = || self.pcm.right().to_vec();
        let (mut l, mut r) = if v.keep_pitch || v.pitch != 0 {
            let semis = v.pitch as f32 / 100.0 + if v.keep_pitch { 0.0 } else { 12.0 * speed.log2() as f32 };
            stretch::stretch(&self.pcm.l, self.pcm.right(), self.pcm.rate, speed, semis)
        } else if speed != 1.0 {
            (stretch::tape(&self.pcm.l, speed), if self.pcm.r.is_some() { stretch::tape(self.pcm.right(), speed) } else { vec![] })
        } else {
            (self.pcm.l.clone(), if self.pcm.r.is_some() { right() } else { vec![] })
        };
        if v.reverse {
            l.reverse();
            r.reverse();
        }
        let r = if self.pcm.r.is_some() { Some(r) } else { None };
        Source::new(Pcm { rate: self.pcm.rate, l, r }, self.original_rate, self.original_channels)
    }
}

/// Any number of channels to one or two.
fn fold(mut ch: Vec<Vec<f32>>) -> Vec<Vec<f32>> {
    if ch.len() <= 2 {
        return ch;
    }
    let n = ch.len();
    let shortest = ch.iter().map(|c| c.len()).min().unwrap_or(0);
    ch.iter_mut().for_each(|c| c.truncate(shortest));
    // Usual order: left, right, centre, bass, then pairs around the listener.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let weight = |c: usize| match (n, c) {
        (_, 0) => (1.0, 0.0),
        (_, 1) => (0.0, 1.0),
        (4, _) => {
            if c == 2 {
                (half, 0.0)
            } else {
                (0.0, half)
            }
        }
        (_, 2) => (half, half),
        (6.., 3) => (0.0, 0.0),
        _ => {
            if (c - if n >= 6 { 4 } else { 3 }).is_multiple_of(2) {
                (half, 0.0)
            } else {
                (0.0, half)
            }
        }
    };
    let mut out = vec![vec![0.0; shortest]; 2];
    let sum: f32 = (0..n).map(|c| weight(c).0).sum();
    for (c, data) in ch.iter().enumerate() {
        let (a, b) = weight(c);
        for (i, v) in data.iter().enumerate() {
            out[0][i] += v * a / sum;
            out[1][i] += v * b / sum;
        }
    }
    out
}

/// A clip's settings that need the sound to be prepared again. Speed is in
/// millionths and pitch in hundredths of a semitone, so they can be compared.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Variant {
    speed: u32,
    pitch: i32,
    keep_pitch: bool,
    reverse: bool,
}

impl Variant {
    pub fn of(c: &foley_core::Clip) -> Self {
        let speed = (c.speed * 1e6).round() as u32;
        Variant {
            speed,
            pitch: (c.pitch * 100.0).round() as i32,
            // Without a change in speed there is nothing to keep.
            keep_pitch: c.keep_pitch && speed != 1_000_000,
            reverse: c.reverse,
        }
    }
    pub fn speed(&self) -> f64 {
        self.speed as f64 / 1e6
    }
    pub fn is_plain(&self) -> bool {
        self.speed == 1_000_000 && self.pitch == 0 && !self.reverse
    }
}

enum Job {
    Load(PathBuf, u32),
    Vary(PathBuf, Variant, Arc<Source>),
}

enum Done {
    Load(PathBuf, Result<Arc<Source>, MediaError>),
    Vary(PathBuf, Variant, Arc<Source>),
}

/// Runs loading on a few threads.
pub struct Loader {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

impl Loader {
    fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (jobs, rx) = channel::<Job>();
        let (tx, done) = channel();
        let rx = Arc::new(Mutex::new(rx));
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 6);
        for _ in 0..threads {
            let (rx, tx, wake) = (rx.clone(), tx.clone(), wake.clone());
            std::thread::spawn(move || {
                loop {
                    let job = match rx.lock() {
                        Ok(r) => r.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    let done = match job {
                        Job::Load(p, rate) => {
                            // A decoder that panics on a strange file must not take the thread along.
                            let got = std::panic::catch_unwind(|| Source::load(&p, rate));
                            let got = got.unwrap_or_else(|_| Err(MediaError::Unreadable(p.clone(), "the file is damaged".into())));
                            Done::Load(p, got.map(Arc::new))
                        }
                        Job::Vary(p, v, s) => Done::Vary(p, v, Arc::new(s.vary(&v))),
                    };
                    if tx.send(done).is_err() {
                        return;
                    }
                    wake();
                }
            });
        }
        Loader { jobs, done }
    }
}

/// Every loaded sound, by file.
pub struct Pool {
    pub rate: u32,
    loader: Loader,
    map: HashMap<PathBuf, State>,
    variants: HashMap<(PathBuf, Variant), Option<Arc<Source>>>,
}

enum State {
    Loading,
    Ready(Arc<Source>),
    Failed(MediaError),
}

impl Pool {
    /// `wake` is called from another thread whenever something is ready.
    pub fn new(rate: u32, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Pool { rate, loader: Loader::new(Arc::new(wake)), map: HashMap::new(), variants: HashMap::new() }
    }

    pub fn request(&mut self, path: &Path) {
        if !self.map.contains_key(path) {
            self.map.insert(path.into(), State::Loading);
            let _ = self.loader.jobs.send(Job::Load(path.into(), self.rate));
        }
    }
    /// Forgets a file so that it is read again.
    pub fn reload(&mut self, path: &Path) {
        self.map.remove(path);
        self.variants.retain(|k, _| k.0 != path);
        self.request(path);
    }
    /// Adds a sound that is already in memory.
    pub fn put(&mut self, path: &Path, s: Arc<Source>) {
        self.map.insert(path.into(), State::Ready(s));
        self.variants.retain(|k, _| k.0 != path);
    }
    pub fn get(&self, path: &Path) -> Option<&Arc<Source>> {
        match self.map.get(path) {
            Some(State::Ready(s)) => Some(s),
            _ => None,
        }
    }
    pub fn error(&self, path: &Path) -> Option<&MediaError> {
        match self.map.get(path) {
            Some(State::Failed(e)) => Some(e),
            _ => None,
        }
    }
    pub fn loading(&self) -> usize {
        self.map.values().filter(|s| matches!(s, State::Loading)).count() + self.variants.values().filter(|v| v.is_none()).count()
    }

    /// The prepared version of a sound, or `None` while it is being made.
    pub fn variant(&mut self, path: &Path, v: Variant) -> Option<Arc<Source>> {
        let s = self.get(path)?.clone();
        if v.is_plain() {
            return Some(s);
        }
        let key = (path.to_path_buf(), v);
        if let Some(have) = self.variants.get(&key) {
            return have.clone();
        }
        self.variants.insert(key, None);
        let _ = self.loader.jobs.send(Job::Vary(path.into(), v, s));
        None
    }
    pub fn peek_variant(&self, path: &Path, v: Variant) -> Option<&Arc<Source>> {
        if v.is_plain() { self.get(path) } else { self.variants.get(&(path.into(), v))?.as_ref() }
    }

    /// Takes in finished work. Returns the files that changed, with errors.
    pub fn poll(&mut self) -> Vec<(PathBuf, Option<MediaError>)> {
        let mut out = vec![];
        while let Ok(d) = self.loader.done.try_recv() {
            match d {
                Done::Load(p, Ok(s)) => {
                    self.map.insert(p.clone(), State::Ready(s));
                    out.push((p, None));
                }
                Done::Load(p, Err(e)) => {
                    self.map.insert(p.clone(), State::Failed(e.clone()));
                    out.push((p, Some(e)));
                }
                Done::Vary(p, v, s) => {
                    // Dragging a clip's edge makes many versions. Keep only recent ones.
                    let old: Vec<_> = self.variants.iter().filter(|(k, s)| k.0 == p && s.is_some()).map(|(k, _)| k.clone()).collect();
                    if old.len() > 24 {
                        old.into_iter().take(8).for_each(|k| {
                            self.variants.remove(&k);
                        });
                    }
                    self.variants.insert((p.clone(), v), Some(s));
                    out.push((p, None));
                }
            }
        }
        out
    }

    /// Loads everything now, on this thread's time. For the command line.
    pub fn wait(&mut self) -> Vec<(PathBuf, MediaError)> {
        let mut bad = vec![];
        while self.loading() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            bad.extend(self.poll().into_iter().filter_map(|(p, e)| Some((p, e?))));
        }
        bad
    }

    pub fn memory(&self) -> usize {
        let size = |s: &Arc<Source>| s.pcm.len() * 4 * s.pcm.channels() as usize;
        self.map.values().filter_map(|s| if let State::Ready(s) = s { Some(size(s)) } else { None }).sum::<usize>()
            + self.variants.values().flatten().map(size).sum::<usize>()
    }
}
