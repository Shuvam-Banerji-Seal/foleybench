//! Effects from other makers: where they are, and what is wrong with them.

use crate::settings::{Settings, state_dir};
use std::path::PathBuf;

/// What the last search found.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub names: Vec<&'static str>,
    pub bad: Vec<(PathBuf, String)>,
}

pub fn folders(s: &Settings) -> Vec<PathBuf> {
    s.plugin_folders.iter().cloned().chain(foley_plugins::folders()).collect()
}

fn memory() -> PathBuf {
    state_dir().join("plugins.json")
}

/// Forgets what is known, so that the next search looks at every file again.
pub fn forget() {
    let _ = std::fs::remove_file(memory());
}

/// Searches, which takes a moment for files that were never seen before.
pub fn scan(folders: &[PathBuf]) -> Found {
    let bad = foley_plugins::scan(folders, &memory());
    Found { names: foley_dsp::more().iter().map(|s| s.name).collect(), bad }
}
