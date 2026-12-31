//! What the app remembers between runs.

use crate::actions::Keymap;
use foley_media::{Format, Quality};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Dark,
    Light,
    Contrast,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Follow {
    /// Turns the page when the playhead reaches the edge.
    #[default]
    Page,
    /// Keeps the playhead in the middle.
    Smooth,
    Off,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clock {
    #[default]
    Timecode,
    Frames,
    Seconds,
    Samples,
    Beats,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub look: Look,
    pub keymap: Keymap,
    /// Shortcuts the user changed: action to keys.
    pub keys: BTreeMap<String, String>,
    pub scale: f32,
    pub calm: bool,
    pub clock: Clock,
    pub follow: Follow,
    pub snap: bool,
    pub snap_hits: bool,
    pub snap_beats: bool,
    pub snap_frames: bool,
    /// The loudest moment of a sound also snaps.
    pub snap_peak: bool,
    pub scrub: bool,
    pub back_to_start: bool,
    pub wave_db: bool,
    pub wave_tint: bool,
    /// Spectrograms instead of waveforms.
    pub spectrum: bool,
    pub device: Option<String>,
    /// The microphone, or the system's default.
    pub input: Option<String>,
    pub volume: f32,
    /// Extra delay per output, in milliseconds, found by measuring.
    pub delay: BTreeMap<String, f32>,
    pub folders: Vec<PathBuf>,
    /// Where to look for plugins besides the usual places.
    pub plugin_folders: Vec<PathBuf>,
    pub liked: BTreeSet<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub format: Format,
    pub quality: Quality,
    /// Which loudness target is chosen, if any.
    pub target: Option<usize>,
    pub show_video: bool,
    pub show_mixer: bool,
    pub show_left: bool,
    pub show_right: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            look: Look::Dark,
            keymap: Keymap::Own,
            keys: BTreeMap::new(),
            scale: 1.0,
            calm: false,
            clock: Clock::Timecode,
            follow: Follow::Page,
            snap: true,
            snap_hits: false,
            snap_beats: false,
            snap_frames: false,
            snap_peak: false,
            scrub: true,
            back_to_start: false,
            wave_db: false,
            wave_tint: true,
            spectrum: false,
            device: None,
            input: None,
            volume: 1.0,
            delay: BTreeMap::new(),
            folders: vec![],
            plugin_folders: vec![],
            liked: BTreeSet::new(),
            recent: vec![],
            format: Format::Wav,
            quality: Quality::default(),
            target: None,
            show_video: true,
            show_mixer: false,
            show_left: true,
            show_right: true,
        }
    }
}

fn home(var: &str, sub: &str) -> PathBuf {
    let set = std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    set.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(sub))).unwrap_or_else(std::env::temp_dir).join("foleybench")
}
pub fn config_dir() -> PathBuf {
    home("XDG_CONFIG_HOME", ".config")
}
pub fn data_dir() -> PathBuf {
    home("XDG_DATA_HOME", ".local/share")
}
pub fn state_dir() -> PathBuf {
    home("XDG_STATE_HOME", ".local/state")
}

impl Settings {
    pub fn load() -> Self {
        let text = std::fs::read_to_string(config_dir().join("settings.json")).unwrap_or_default();
        let mut s: Settings = serde_json::from_str(&text).unwrap_or_default();
        s.scale = s.scale.clamp(0.6, 2.5);
        s.volume = s.volume.clamp(0.0, 1.0);
        s
    }
    pub fn save(&self) {
        let dir = config_dir();
        let tmp = dir.join("settings.json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(self)
            && std::fs::create_dir_all(&dir).is_ok()
            && std::fs::write(&tmp, text).is_ok()
        {
            let _ = std::fs::rename(tmp, dir.join("settings.json"));
        }
    }
    pub fn remember(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.into());
        self.recent.truncate(12);
    }
}
