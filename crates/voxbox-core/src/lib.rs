//! voxbox's viewer: reading NIfTI / MGH / NRRD / MRtrix volumes and DICOM series, rendering slices, the UI and the app state. Nothing here talks to a
//! terminal or a browser: the terminal app (`voxbox`) and the web viewer (`voxbox-web`) each feed it events and show
//! what it draws.
//!
//! It is published to crates.io only because `voxbox` depends on it. It is not a library for other programs: its API
//! changes whenever the app needs it to, in any release, and each `voxbox` release uses exactly the matching version.

/// The version: `0.6.0` for a release, and in a local build the commit too, `0.6.0+79.g835e7c7` (see build.rs).
pub const VERSION: &str = env!("VOXBOX_VERSION");

/// What voxbox is, in a line (the About box; the terminal app's package description starts with it).
pub const TAGLINE: &str = "Terminal viewer for neuroimaging volumes";

pub mod action;
pub mod app;
pub mod dump;
pub mod files;
pub mod gz;
pub mod input;
pub mod link;
pub mod load;
pub mod render;
pub mod snapshot;
pub mod ui;
pub mod vfs;
pub mod vol;
