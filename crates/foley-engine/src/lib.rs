//! Mixing, playing and rendering a project.
//!
//! [`Graph`] turns a project into sound, block by block. The same graph is used
//! for the speakers ([`Player`]) and for files ([`render`]), so they match.

mod build;
pub mod device;
mod graph;
pub mod input;
pub mod loudness;
mod player;
mod render;

pub use build::{Builder, Missing};
pub use graph::{Graph, Meter};
pub use player::{Click, Controls, Player, Report, player};
pub use render::{Job, Render, Rendered, prepare, prepare_clip, render};
