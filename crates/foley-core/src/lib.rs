//! The Foleybench project model and its editing rules.
//!
//! Nothing here does audio or drawing. Everything is plain data plus pure
//! functions, so the rules can be tested without a sound card or a window.

pub mod curve;
pub mod edit;
pub mod file;
pub mod history;
pub mod model;
pub mod overlap;
pub mod snap;
pub mod time;

pub use curve::{Curve, Key, Shape};
pub use edit::EditError;
pub use file::{FileError, load, save};
pub use history::History;
pub use model::*;
pub use overlap::{Gate, resolve};
pub use time::{FLICKS, FrameRate, Time};

/// Silence, as far as levels are concerned.
pub const MIN_DB: f32 = -96.0;

/// Decibels to a linear factor. Anything at or below [`MIN_DB`] is silence.
pub fn db_to_gain(db: f32) -> f32 {
    if db <= MIN_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

/// A linear factor to decibels, never below [`MIN_DB`].
pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 0.0 { MIN_DB } else { (20.0 * gain.log10()).max(MIN_DB) }
}
