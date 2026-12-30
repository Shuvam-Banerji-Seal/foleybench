//! Reading, writing and preparing sound and video.
//!
//! Common formats are decoded here. Anything else, and all video, goes through
//! the `ffmpeg` program.

mod decode;
pub mod encode;
mod pool;
pub mod video;

pub use decode::{decode, file_hash};
pub use encode::{Format, Quality, mux, write};
pub use pool::{Loader, Pcm, Pool, Source, Variant};

use std::path::PathBuf;

#[derive(Debug, Clone, thiserror::Error)]
pub enum MediaError {
    #[error("{0} could not be opened: {1}")]
    Open(PathBuf, String),
    #[error("{0} has no sound in it")]
    NoSound(PathBuf),
    #[error("{0} is not a sound or video file that can be read ({1})")]
    Unreadable(PathBuf, String),
    #[error("FFmpeg is needed for this, but it is not installed")]
    NoFfmpeg,
    #[error("FFmpeg failed: {0}")]
    Ffmpeg(String),
    #[error("The file could not be written: {0}")]
    Write(String),
}

/// File endings worth offering in a file dialog.
pub const AUDIO: &[&str] =
    &["wav", "aif", "aiff", "flac", "mp3", "ogg", "oga", "opus", "m4a", "aac", "wma", "caf", "w64", "ac3", "mka", "weba", "bwf"];
pub const VIDEO: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "m4v", "mxf", "mpg", "mpeg", "gif", "wmv", "ts"];

pub fn is_video(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO.contains(&e.to_lowercase().as_str()))
}
pub fn is_audio(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO.contains(&e.to_lowercase().as_str()))
}
