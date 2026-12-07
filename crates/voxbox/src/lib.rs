//! voxbox: a terminal viewer for NIfTI neuroimaging volumes. The viewer itself is `voxbox-core`; this crate is the
//! terminal around it: command line, crossterm events, terminal graphics, and snapshots printed in the terminal.

pub mod cli;
pub mod detect;
pub mod events;
pub mod print;
pub mod term;
