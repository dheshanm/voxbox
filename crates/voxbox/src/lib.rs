//! voxbox: a terminal viewer for neuroimaging volumes (NIfTI, MGH, NRRD, MRtrix, DICOM). The viewer itself is `voxbox-core`; this crate is the
//! terminal around it: command line, crossterm events, terminal graphics, and snapshots printed in the terminal.

pub mod cli;
pub mod detect;
pub mod events;
pub mod print;
pub mod term;
