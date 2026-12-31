//! The Foleybench app and its command line.

pub mod actions;
pub mod app;
mod chains;
mod check;
mod cli;
pub mod demo;
mod dialogs;
mod effects;
pub mod library;
mod panels;
mod plugins;
pub mod session;
pub mod settings;
pub mod theme;
pub mod timeline;
mod widgets;

pub use cli::run;
