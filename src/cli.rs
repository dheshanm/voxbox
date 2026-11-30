//! Command-line arguments (in the library so tests, completions and the man page can use them).

use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use crate::app::Startup;
use crate::render::cmap::Colormap;
use crate::render::gfx::Choice;

/// View a NIfTI volume in the terminal: axial, coronal and sagittal panes through one cursor; step slices and
/// volumes, show/hide/maximise panes. Reads .nii, .nii.gz and .hdr/.img (NIfTI-1, NIfTI-2, Analyze).
#[derive(Parser, Debug)]
#[command(name = "voxbox", version = crate::VERSION, about)]
pub struct Args {
    /// Images to open (.nii, .nii.gz, .hdr, .img), directories (searched recursively) or quoted globs
    /// ('sub-*/anat/*T1w.nii.gz', '**' included). With several, `n` / `p` switch and `o` picks one.
    #[arg(value_name = "FILE", required_unless_present = "detect", num_args = 1..)]
    pub files: Vec<PathBuf>,

    /// Start with the cursor at this world position in mm (scanner/template space), e.g. `--at -42,-20,10`.
    /// Positions outside the image are moved to the nearest voxel.
    #[arg(long, value_name = "X,Y,Z", allow_hyphen_values = true, value_parser = parse_at)]
    pub at: Option<[f64; 3]>,

    /// Start at this volume of a 4D series, counting from 0 (the last volume if N is too large).
    #[arg(long = "vol", value_name = "N")]
    pub vol: Option<usize>,

    /// Start with this display window (scaled values) instead of the automatic range, e.g. `--window 0,1200`.
    /// `r` still resets to the automatic range.
    #[arg(long, value_name = "LO,HI", allow_hyphen_values = true, value_parser = parse_window)]
    pub window: Option<(f32, f32)>,

    /// Start with this colour map (`c` / `C` cycle while running).
    #[arg(long, value_enum, value_name = "MAP", default_value_t = Colormap::Gray)]
    pub cmap: Colormap,

    /// Terminal image protocol for full-resolution slices. `auto` uses one when the terminal confirms support
    /// and falls back to half blocks otherwise (`g` switches while running).
    #[arg(long, value_enum, default_value_t = Graphics::Auto)]
    pub graphics: Graphics,

    /// Colour depth. `auto` uses truecolor when the terminal advertises it (COLORTERM), else 256 colours.
    #[arg(long, value_enum, default_value_t = Colors::Auto)]
    pub color: Colors,

    /// Font cell height / width. 2.0 suits most fonts; adjust if images look squashed or stretched.
    #[arg(long, default_value_t = 2.0)]
    pub cell_aspect: f64,

    /// Interpolate (bilinear) when enlarging instead of showing crisp voxels (`s` switches while running).
    #[arg(long)]
    pub smooth: bool,

    /// Don't capture the mouse (keeps the terminal's own text selection; no click/scroll/drag in voxbox).
    #[arg(long)]
    pub no_mouse: bool,

    /// Append a debug log to this file (stdout belongs to the TUI). Filter with RUST_LOG.
    #[arg(long, value_name = "PATH")]
    pub log: Option<PathBuf>,

    /// Print the header and derived orientation of each file as text and exit (no TUI).
    #[arg(long)]
    pub dump: bool,

    /// With --dump: one JSON object per file, one per line (JSON Lines), for scripts (`| jq`).
    #[arg(long, requires = "dump")]
    pub json: bool,

    /// Print what the terminal reports (image protocol, cell size in pixels) and exit.
    #[arg(long)]
    pub detect: bool,
}

impl Args {
    /// The start-up position, volume and window, applied once the volume has loaded.
    pub fn startup(&self) -> Startup {
        Startup { at: self.at, vol: self.vol, window: self.window }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Graphics {
    Auto,
    Kitty,
    Sixel,
    Iterm2,
    Off,
}

impl From<Graphics> for Choice {
    fn from(g: Graphics) -> Choice {
        match g {
            Graphics::Auto => Choice::Auto,
            Graphics::Kitty => Choice::Kitty,
            Graphics::Sixel => Choice::Sixel,
            Graphics::Iterm2 => Choice::Iterm2,
            Graphics::Off => Choice::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Colors {
    Auto,
    Truecolor,
    #[value(name = "256")]
    Ansi256,
}

/// Comma-separated finite numbers, exactly `n` of them.
fn numbers(s: &str, n: usize) -> Result<Vec<f64>, String> {
    let v: Vec<f64> = s
        .split(',')
        .map(|x| x.trim().parse::<f64>().map_err(|_| format!("`{}` is not a number", x.trim())))
        .collect::<Result<_, _>>()?;
    if v.len() != n {
        return Err(format!("expected {n} comma-separated numbers, got {}", v.len()));
    }
    if let Some(x) = v.iter().find(|x| !x.is_finite()) {
        return Err(format!("`{x}` is not a finite number"));
    }
    Ok(v)
}

/// `X,Y,Z` in mm.
pub fn parse_at(s: &str) -> Result<[f64; 3], String> {
    let v = numbers(s, 3)?;
    Ok([v[0], v[1], v[2]])
}

/// `LO,HI` with LO < HI.
pub fn parse_window(s: &str) -> Result<(f32, f32), String> {
    let v = numbers(s, 2)?;
    if v[0] >= v[1] {
        return Err(format!("LO ({}) must be less than HI ({})", v[0], v[1]));
    }
    Ok((v[0] as f32, v[1] as f32))
}
