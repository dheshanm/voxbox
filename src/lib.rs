//! voxbox: a terminal viewer for NIfTI neuroimaging volumes.

/// `0.1.0+b12` (release build number, see build.rs).
pub const VERSION: &str = env!("VOXBOX_VERSION");

pub mod action;
pub mod app;
#[cfg(feature = "tui")]
pub mod cli;
#[cfg(feature = "tui")]
pub mod detect;
pub mod dump;
pub mod files;
pub mod gz;
pub mod input;
pub mod load;
pub mod render;
pub mod snapshot;
pub mod ui;
pub mod vfs;
pub mod vol;
