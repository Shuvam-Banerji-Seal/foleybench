//! Saving and loading. A project is JSON, so it can be read, compared and
//! kept in git.

use crate::{Project, model::VERSION};
use std::{fs, io::Write, path::Path};

#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("Could not read or write the project: {0}")]
    Io(#[from] std::io::Error),
    #[error("This is not a Foleybench project, or it is damaged: {0}")]
    Format(#[from] serde_json::Error),
    #[error("This project was made by a newer Foleybench (format {found}, this version reads up to {VERSION})")]
    Newer { found: u64 },
}

pub fn to_text(p: &Project) -> Result<String, FileError> {
    Ok(serde_json::to_string_pretty(p)?)
}

pub fn from_text(text: &str) -> Result<Project, FileError> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let found = value.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
    if found > VERSION as u64 {
        return Err(FileError::Newer { found });
    }
    let mut p: Project = serde_json::from_value(value)?;
    p.version = VERSION;
    p.repair();
    Ok(p)
}

/// Writes beside the old file and then swaps, so a crash or a full disk never
/// leaves half a project. Media inside the project's folder is stored by
/// relative path, so the folder can be moved.
pub fn save(p: &Project, path: &Path) -> Result<(), FileError> {
    let mut p = p.clone();
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let full = fs::canonicalize(dir)?;
    p.each_path(|m| {
        if let Ok(rel) = m.strip_prefix(&full) {
            *m = rel.to_path_buf();
        }
    });
    let tmp = path.with_extension("foley.tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(to_text(&p)?.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Project, FileError> {
    let mut p = from_text(&fs::read_to_string(path)?)?;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let full = fs::canonicalize(dir)?;
    p.each_path(|m| {
        if m.is_relative() {
            *m = full.join(&*m);
        }
    });
    Ok(p)
}
