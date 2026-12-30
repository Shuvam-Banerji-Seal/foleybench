//! The user's own sound folders: finding, searching and comparing.

use crate::{session::Wake, settings::state_dir};
use foley_dsp::analysis::Features;
use foley_media::Source;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    time::UNIX_EPOCH,
};

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// Lower-case name and folders, for searching.
    text: String,
    pub facts: Option<Facts>,
}

/// What is remembered about a file.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Facts {
    changed: u64,
    pub secs: f32,
    pub peak_db: f32,
    pub rms_db: f32,
    pub bright: f32,
    pub noisy: f32,
    pub peak_at: f32,
    bands: [f32; 12],
}

impl Facts {
    fn new(f: &Features, changed: u64) -> Self {
        Facts {
            changed,
            secs: f.secs,
            peak_db: f.peak_db,
            rms_db: f.rms_db,
            bright: f.bright,
            noisy: f.noisy,
            peak_at: f.peak_at,
            bands: f.bands,
        }
    }
    fn features(&self) -> Features {
        Features {
            secs: self.secs,
            peak_db: self.peak_db,
            rms_db: self.rms_db,
            bright: self.bright,
            noisy: self.noisy,
            peak_at: self.peak_at,
            bands: self.bands,
        }
    }
}

enum News {
    Files(u64, Vec<PathBuf>),
    Facts(u64, PathBuf, Facts),
    Done(u64),
}

pub struct Library {
    pub entries: Vec<Entry>,
    pub query: String,
    pub shown: Vec<usize>,
    filtered: Option<(String, usize)>,
    pub scanning: bool,
    pub learned: usize,
    news: (Sender<News>, Receiver<News>),
    /// Raised by every new scan, so that older ones stop.
    turn: Arc<AtomicU64>,
    wake: Wake,
    known: HashMap<PathBuf, Facts>,
    tried: Vec<PathBuf>,
}

/// Visits every sound file below a folder.
pub fn walk(dir: &Path, depth: usize, f: &mut dyn FnMut(&Path)) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut list: Vec<PathBuf> = list.flatten().map(|e| e.path()).collect();
    list.sort();
    for p in list {
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if p.is_dir() {
            if depth > 0 {
                walk(&p, depth - 1, f);
            }
        } else if foley_media::is_audio(&p) {
            f(&p);
        }
    }
}

/// Splits `MetalDoor_Slam-02` into words.
fn words(p: &Path, roots: &[PathBuf]) -> String {
    let below = roots.iter().find_map(|r| p.strip_prefix(r).ok()).unwrap_or(p);
    let mut out = String::new();
    let mut last = ' ';
    for c in below.with_extension("").to_string_lossy().chars() {
        if c.is_uppercase() && last.is_lowercase() {
            out.push(' ');
        }
        out.push(if c.is_alphanumeric() { c } else { ' ' });
        last = c;
    }
    out.to_lowercase()
}

/// Different words for the same thing.
const ALIKE: &[&[&str]] = &[
    &["whoosh", "swoosh", "swish", "pass", "flyby", "transition"],
    &["hit", "impact", "slam", "punch", "thud", "bang", "boom"],
    &["click", "tick", "tap", "button", "switch", "ui", "interface"],
    &["riser", "rise", "buildup", "uplifter", "swell"],
    &["pop", "bubble", "plop"],
    &["ambience", "ambient", "atmosphere", "room", "background", "atmos"],
    &["footstep", "footsteps", "step", "walk", "foley"],
    &["glitch", "digital", "stutter", "error"],
    &["bell", "chime", "ding", "notification", "alert"],
    &["water", "splash", "rain", "wave", "drip"],
    &["paper", "page", "book", "card"],
    &["cloth", "fabric", "clothes"],
    &["wind", "air", "breeze", "gust"],
];

impl Library {
    pub fn new(folders: &[PathBuf], wake: Wake) -> Self {
        let known =
            std::fs::read_to_string(state_dir().join("sounds.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut l = Library {
            entries: vec![],
            query: String::new(),
            shown: vec![],
            filtered: None,
            scanning: false,
            learned: 0,
            news: channel(),
            turn: Arc::new(AtomicU64::new(0)),
            wake,
            known,
            tried: vec![],
        };
        l.scan(folders);
        l
    }

    /// Lists all files at once, then learns about them in the background.
    pub fn scan(&mut self, folders: &[PathBuf]) {
        let turn = self.turn.fetch_add(1, Relaxed) + 1;
        self.entries.clear();
        self.filtered = None;
        self.learned = 0;
        if folders.is_empty() {
            return;
        }
        self.scanning = true;
        let (tx, folders, known, now, wake) =
            (self.news.0.clone(), folders.to_vec(), self.known.clone(), self.turn.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let mut files = vec![];
            folders.iter().for_each(|f| walk(f, 12, &mut |p| files.push(p.to_path_buf())));
            let _ = tx.send(News::Files(turn, files.clone()));
            wake();
            let next = AtomicU64::new(0);
            // Leaves most of the computer free for the mix.
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get() / 4).clamp(1, 4);
            std::thread::scope(|s| {
                for _ in 0..cores {
                    s.spawn(|| {
                        while let Some(p) = files.get(next.fetch_add(1, Relaxed) as usize) {
                            if now.load(Relaxed) != turn {
                                return;
                            }
                            let changed = std::fs::metadata(p)
                                .and_then(|m| m.modified())
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map_or(0, |d| d.as_secs());
                            let facts = match known.get(p) {
                                Some(f) if f.changed == changed => Some(*f),
                                _ => std::panic::catch_unwind(|| Source::load(p, 48_000))
                                    .ok()
                                    .and_then(|r| r.ok())
                                    .map(|s| Facts::new(&s.features, changed)),
                            };
                            if let Some(f) = facts {
                                let _ = tx.send(News::Facts(turn, p.clone(), f));
                            }
                        }
                    });
                }
            });
            let _ = tx.send(News::Done(turn));
            wake();
        });
    }

    pub fn poll(&mut self) {
        let turn = self.turn.load(Relaxed);
        let mut place: HashMap<PathBuf, usize> = HashMap::new();
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Files(t, list) if t == turn => {
                    self.entries = list
                        .into_iter()
                        .map(|p| Entry {
                            name: p.file_stem().unwrap_or_default().to_string_lossy().to_string(),
                            text: words(&p, &[]),
                            facts: self.known.get(&p).copied(),
                            path: p,
                        })
                        .collect();
                    self.filtered = None;
                }
                News::Facts(t, p, f) if t == turn => {
                    if place.is_empty() {
                        place = self.entries.iter().enumerate().map(|(i, e)| (e.path.clone(), i)).collect();
                    }
                    if let Some(e) = place.get(&p).and_then(|i| self.entries.get_mut(*i)) {
                        e.facts = Some(f);
                    }
                    self.learned += 1;
                    self.known.insert(p, f);
                }
                News::Done(t) if t == turn => {
                    self.scanning = false;
                    let dir = state_dir();
                    if let Ok(text) = serde_json::to_string(&self.known)
                        && std::fs::create_dir_all(&dir).is_ok()
                    {
                        let _ = std::fs::write(dir.join("sounds.json"), text);
                    }
                }
                _ => {}
            }
        }
        self.filter();
    }

    /// Every word must match, itself or by a word with the same meaning.
    /// `<2s`, `>5s`, `bright`, `dark`, `tonal` and `noisy` also work.
    fn filter(&mut self) {
        let key = (self.query.clone(), self.entries.len());
        if self.filtered.as_ref() == Some(&key) {
            return;
        }
        let q = self.query.to_lowercase();
        let parts: Vec<&str> = q.split_whitespace().collect();
        let mut hits: Vec<(i32, usize)> = vec![];
        'next: for (i, e) in self.entries.iter().enumerate() {
            let mut score = 0;
            for w in &parts {
                let secs = |s: &str| s.trim_end_matches('s').parse::<f32>().ok();
                let fact = |f: &dyn Fn(&Facts) -> bool| e.facts.as_ref().is_some_and(f);
                if let Some(s) = w.strip_prefix('<').and_then(secs) {
                    if !fact(&|f| f.secs < s) {
                        continue 'next;
                    }
                } else if let Some(s) = w.strip_prefix('>').and_then(secs) {
                    if !fact(&|f| f.secs > s) {
                        continue 'next;
                    }
                } else if e.name.to_lowercase().starts_with(w) {
                    score += 4;
                } else if e.text.split(' ').any(|t| t.starts_with(w)) {
                    score += 3;
                } else if e.text.contains(w) {
                    score += 2;
                } else if ALIKE.iter().filter(|g| g.contains(w)).flat_map(|g| g.iter()).any(|a| e.text.contains(a)) {
                    score += 1;
                } else if !match *w {
                    "bright" => fact(&|f| f.bright > 4000.0),
                    "dark" => fact(&|f| f.bright < 800.0),
                    "tonal" => fact(&|f| f.noisy < 0.02),
                    "noisy" => fact(&|f| f.noisy > 0.2),
                    "short" => fact(&|f| f.secs < 1.0),
                    "long" => fact(&|f| f.secs > 10.0),
                    _ => false,
                } {
                    continue 'next;
                }
            }
            hits.push((-score, i));
        }
        hits.sort();
        self.shown = hits.into_iter().map(|h| h.1).collect();
        self.filtered = Some(key);
    }

    /// The most alike sound not tried yet. Goes round again after ten.
    pub fn similar(&mut self, to: &Path, f: &Features) -> Option<PathBuf> {
        if self.tried.len() > 10 {
            self.tried.clear();
        }
        self.tried.push(to.into());
        let best = self
            .entries
            .iter()
            .filter(|e| e.path != to && !self.tried.contains(&e.path))
            .filter_map(|e| Some((e.facts?.features().distance(f), &e.path)))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(best.1.clone())
    }

    /// Credit text from a `.txt` or `.json` file beside the sound, if any.
    pub fn credit(&self, p: &Path) -> String {
        ["txt", "license", "credit"]
            .iter()
            .find_map(|e| std::fs::read_to_string(p.with_extension(e)).ok())
            .map(|t| t.trim().chars().take(400).collect())
            .unwrap_or_default()
    }
}
