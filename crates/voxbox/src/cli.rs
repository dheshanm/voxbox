//! Command-line arguments (in the library so tests, completions and the man page can use them).

use std::path::PathBuf;

use clap::{CommandFactory, Parser, ValueEnum};
use clap_complete::Shell;

use crate::term::Choice;
use voxbox_core::app::{At, Startup};
use voxbox_core::link::{Link, Share};
use voxbox_core::render::cmap::{ColorMode, Colormap};
use voxbox_core::render::layer::{Kind, LayerSpec};

/// View a neuroimaging volume in the terminal: axial, coronal and sagittal panes through one cursor; step slices and
/// volumes, show/hide/maximise panes. Reads .nii, .nii.gz and .hdr/.img (NIfTI-1, NIfTI-2, Analyze), FreeSurfer
/// .mgz/.mgh, NRRD .nrrd/.nhdr, MRtrix .mif/.mih and DICOM series (any file of a series opens all of it; JPEG, RLE and
/// JPEG 2000 compressed ones too).
#[derive(Parser, Debug)]
#[command(name = "voxbox", version = voxbox_core::VERSION, about)]
pub struct Args {
    /// Images to open (.nii, .nii.gz, .hdr, .img, .mgz, .mgh, .nrrd, .nhdr, .mif, .mih, a DICOM file), directories (searched
    /// recursively; DICOM folders give one file per series) or quoted globs
    /// ('sub-*/anat/*T1w.nii.gz', '**' included). With several, `n` / `p` switch and `o` picks one. With none,
    /// voxbox starts on its welcome screen (`o` opens a file browser).
    #[arg(value_name = "FILE", value_hint = clap::ValueHint::AnyPath)]
    pub files: Vec<PathBuf>,

    /// Start with the cursor at this world position in mm (scanner/template space), e.g. `--at -42,-20,10`,
    /// or at these voxel (slice) indices as stored in the file, counting from 0 (what the status bar shows as
    /// `vox`), e.g. `--at vox:90,108,90`. Positions outside the image are moved to the nearest voxel.
    #[arg(long, value_name = "X,Y,Z|vox:I,J,K", allow_hyphen_values = true, value_parser = parse_at)]
    pub at: Option<At>,

    /// Start at this volume of a 4D series, counting from 0 (the last volume if N is too large).
    #[arg(long = "vol", value_name = "N")]
    pub vol: Option<usize>,

    /// Start with this display window (scaled values) instead of the automatic range, e.g. `--window 0,1200`.
    /// `r` still resets to the automatic range.
    #[arg(long, value_name = "LO,HI", allow_hyphen_values = true, value_parser = parse_window)]
    pub window: Option<(f32, f32)>,

    /// Start with this colour map (`c` / `C` cycle while running).
    #[arg(long, value_name = "MAP", default_value = "gray", value_parser = colormaps())]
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

    /// Draw this image over the others with a colour map (repeatable): a statistical map, mask or probability
    /// map, on any grid (it is looked up through world mm). Options after a colon, e.g.
    /// `zstat1.nii.gz:cmap=hot,lo=3.1,hi=8,opacity=0.7` (`vol=N` picks a volume of a 4D file). Zero and values
    /// below `lo` are transparent.
    #[arg(
        long,
        value_name = "FILE[:OPTS]",
        value_parser = parse_overlay,
        conflicts_with = "dump",
        value_hint = clap::ValueHint::FilePath
    )]
    pub overlay: Vec<LayerSpec>,

    /// Draw this label image (segmentation, parcellation, atlas) over the others (repeatable), coloured and named
    /// by a lookup table: `aseg.nii.gz:lut=FreeSurferColorLUT.txt,outline,opacity=0.5`. FreeSurfer and FSLeyes
    /// (.lut) tables are read; without one, FreeSurfer-named images use $FREESURFER_HOME's table, others get
    /// generated colours.
    #[arg(
        long,
        value_name = "FILE[:OPTS]",
        value_parser = parse_labels,
        conflicts_with = "dump",
        value_hint = clap::ValueHint::FilePath
    )]
    pub labels: Vec<LayerSpec>,

    /// Start in the radiological convention: the patient's right on the screen's left (`R` switches while running;
    /// also the default for `--snapshot`, as its `radio` option).
    #[arg(long)]
    pub radiological: bool,

    /// Interpolate (bilinear) when enlarging instead of showing crisp voxels (`s` switches while running).
    #[arg(long)]
    pub smooth: bool,

    /// How long jump mode (`'`) waits for the next label after a pick before it ends, in milliseconds.
    #[arg(
        long,
        value_name = "MS",
        default_value_t = voxbox_core::app::JUMP_TIMEOUT.as_millis() as u64,
        value_parser = clap::value_parser!(u64).range(100..=10_000)
    )]
    pub jump_timeout: u64,

    /// Volumes per second when playing through a 4D image, negative to play backward (Space plays and pauses;
    /// `<` / `>` change the speed and direction as it runs).
    #[arg(
        long,
        value_name = "N",
        default_value_t = voxbox_core::app::PLAY_FPS,
        value_parser = parse_fps,
        allow_negative_numbers = true
    )]
    pub fps: f64,

    /// Don't capture the mouse (keeps the terminal's own text selection; no click/scroll/drag in voxbox).
    #[arg(long)]
    pub no_mouse: bool,

    /// Hide the menubar (File, View, …) on the top row; M still opens the menus.
    #[arg(long)]
    pub no_menu: bool,

    /// Show the layer thumbnails: each image of the stack on its own, beside the panes when there is room (`u`
    /// turns them on and off while running).
    #[arg(long)]
    pub strip: bool,

    /// Append a debug log to this file (stdout belongs to the TUI). Filter with RUST_LOG.
    #[arg(long, value_name = "PATH", value_hint = clap::ValueHint::FilePath)]
    pub log: Option<PathBuf>,

    /// Save a slice as a PNG and exit instead of opening the viewer (repeatable; `S` saves a pane while running).
    /// One plane through the cursor (`--at`, or the centre), one pixel per voxel, with the `--window`, `--cmap`,
    /// `--vol` and layers given: `ax.png:plane=axial,slice=91,scale=2`. `plane` is axial, coronal or sagittal;
    /// `slice` counts from 1 as the pane titles do; `scale` enlarges each voxel to N×N pixels; `radio` mirrors left
    /// and right. `lightbox[=N]` saves N evenly spaced slices (default 24, or as many as suit the terminal for `-`)
    /// in a grid instead, spread over the slices with data (`full`: all of them), in `cols=C` columns. The name may
    /// hold {stem}, {plane}, {slice} (`lightbox` for a lightbox) and {vol}, and must hold
    /// {stem} with several files. `-` draws it in the terminal (PNG bytes when piped).
    #[arg(
        long,
        value_name = "OUT[:OPTS]",
        value_parser = parse_snapshot,
        allow_hyphen_values = true,
        conflicts_with_all = ["dump", "detect"],
        value_hint = clap::ValueHint::FilePath
    )]
    pub snapshot: Vec<voxbox_core::snapshot::Spec>,

    /// Print the header and derived orientation of each file as text and exit (no TUI).
    #[arg(long)]
    pub dump: bool,

    /// With --dump: one JSON object per file, one per line (JSON Lines), for scripts (`| jq`).
    #[arg(long, requires = "dump")]
    pub json: bool,

    /// Print a link that opens each file in the web viewer (`voxbox-server`) and exit, with the layers, position,
    /// volume, colour map and window given here, for QC reports or a chat. The viewer's address comes from
    /// $VOXBOX_SHARE_URL; for a server started with named mounts, $VOXBOX_SHARE_MOUNTS says how they map
    /// (`bids=/data/bids,scratch=/scratch/lab`). `Y` in the viewer copies the link to what it shows (without
    /// $VOXBOX_SHARE_URL, the voxbox command that opens it).
    #[arg(long, conflicts_with_all = ["dump", "detect", "snapshot"])]
    pub link: bool,

    /// Print the voxbox version and what the terminal supports (image protocol, cell size, colours), suggest what
    /// to change for full-resolution images, and exit. Include it when reporting a problem.
    #[arg(long)]
    pub detect: bool,

    /// Print a completion script for this shell and exit, e.g. `voxbox --completions zsh > ~/.zfunc/_voxbox`.
    #[arg(long, value_name = "SHELL", exclusive = true)]
    pub completions: Option<Shell>,

    /// Print the man page (roff) and exit, e.g. `voxbox --man > ~/.local/share/man/man1/voxbox.1`.
    #[arg(long, exclusive = true)]
    pub man: bool,
}

/// The completion script for `shell`.
pub fn completions(shell: Shell, out: &mut dyn std::io::Write) {
    clap_complete::generate(shell, &mut Args::command(), "voxbox", out);
}

/// The man page, `voxbox(1)`, as roff: clap's sections, plus the keys (from the in-app help) and examples.
pub fn man(out: &mut dyn std::io::Write) -> std::io::Result<()> {
    use clap_mangen::roff::{Roff, bold, roman};
    let m = clap_mangen::Man::new(Args::command());
    m.render_title(out)?;
    m.render_name_section(out)?;
    m.render_synopsis_section(out)?;
    m.render_description_section(out)?;
    m.render_options_section(out)?;

    let mut r = Roff::new();
    r.control("SH", ["KEYS"]);
    r.text([roman("In the viewer (press ? for the same list):")]);
    for (title, items) in voxbox_core::ui::HELP {
        r.control("SS", [if title.is_empty() { "General" } else { title }]);
        for (keys, what) in *items {
            r.control("TP", []);
            r.text([bold(*keys)]);
            r.text([roman(*what)]);
        }
    }
    r.control("SH", ["EXAMPLES"]);
    for (cmd, what) in [
        ("voxbox", "Browse for an image, starting in the current directory."),
        ("voxbox sub-01_T1w.nii.gz", "View one image."),
        ("voxbox sub-*/anat/*T1w.nii.gz", "Step through several files with n and p; o picks one."),
        ("voxbox --at -42,-20,10 --cmap hot zstat1.nii.gz", "Start at a world position (mm) with a colour map."),
        ("voxbox --at vox:90,108,90 sub-01_T1w.nii.gz", "Start at voxel (slice) indices i, j, k."),
        (
            "voxbox T1w.nii.gz --overlay zstat1.nii.gz:lo=3.1,hi=8",
            "A statistical map over an anatomical image, thresholded at 3.1.",
        ),
        (
            "voxbox T1w.nii.gz --labels aparc+aseg.nii.gz:lut=FreeSurferColorLUT.txt,outline",
            "Segmentation outlines, with each label's name at the cursor.",
        ),
        ("voxbox --dump --json bids/ | jq .orientation", "Header and orientation of every image, as JSON Lines."),
        (
            "VOXBOX_SHARE_URL=https://voxbox.lab.org voxbox --link --at 0,-20,10 sub-01_T1w.nii.gz",
            "A link that opens the image at that position in the web viewer, to paste in a chat.",
        ),
        (
            "voxbox T1w.nii.gz --snapshot cor.png:plane=coronal,slice=120",
            "Save coronal slice 120 as a PNG, without opening the viewer.",
        ),
        (
            "voxbox --snapshot 'qc/{stem}_{plane}.png:plane=sagittal' sub-*/anat/*T1w.nii.gz",
            "A mid-sagittal PNG of every T1w image, named after each file.",
        ),
        (
            "voxbox --snapshot 'qc/{stem}_{plane}.png:plane=axial,lightbox' sub-*/anat/*T1w.nii.gz",
            "An axial lightbox (24 slices spread over the brain) of every T1w image, for QC.",
        ),
    ] {
        r.control("TP", []);
        r.text([bold(cmd)]);
        r.text([roman(what)]);
    }
    r.to_writer(out)?;
    m.render_version_section(out)
}

impl Args {
    /// The start-up position, volume and window, applied once the volume has loaded.
    pub fn startup(&self) -> Startup {
        Startup { at: self.at, vol: self.vol, window: self.window }
    }

    /// `--link`: the link to `file` with these options, as `share` names files.
    pub fn link(&self, file: &std::path::Path, share: &Share) -> Result<String, String> {
        let src =
            |p: &std::path::Path| share.source(p).ok_or_else(|| format!("{}: can't name it in a link", p.display()));
        let mut layers = Vec::new();
        for spec in self.overlay.iter().chain(&self.labels) {
            let mut l = spec.clone();
            l.path = PathBuf::from(src(&spec.path)?);
            l.lut = spec.lut.as_deref().map(src).transpose()?.map(PathBuf::from);
            layers.push(l);
        }
        let link = Link {
            open: vec![src(file)?],
            layers,
            at: self.at,
            vol: self.vol,
            cmap: (self.cmap != Colormap::Gray).then_some(self.cmap),
            window: self.window,
        };
        Ok(link.encode(&share.base))
    }
}

/// Where links point, from the environment: $VOXBOX_SHARE_URL (the web viewer's address), and $VOXBOX_SHARE_MOUNTS
/// for a server with named mounts (`bids=/data/bids,scratch=/scratch/lab`: `/data/bids/x` is `/bids/x` in links).
pub fn share_from_env() -> Result<Option<Share>, String> {
    let Some(base) = std::env::var("VOXBOX_SHARE_URL").ok().filter(|b| !b.trim().is_empty()) else {
        return Ok(None);
    };
    let mut mounts = Vec::new();
    for m in std::env::var("VOXBOX_SHARE_MOUNTS").unwrap_or_default().split(',').map(str::trim) {
        if m.is_empty() {
            continue;
        }
        let (name, local) = m
            .split_once('=')
            .filter(|(n, l)| !n.is_empty() && l.starts_with('/'))
            .ok_or_else(|| format!("VOXBOX_SHARE_MOUNTS: `{m}` is not NAME=/absolute/path"))?;
        mounts.push((PathBuf::from(local), format!("/{}", name.trim_matches('/'))));
    }
    Ok(Some(Share { base: base.trim().to_string(), mounts: Some(mounts) }))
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

impl Colors {
    /// The colour mode to draw with: detected from the environment for `auto`.
    pub fn mode(self) -> ColorMode {
        match self {
            Colors::Auto => ColorMode::detect(),
            Colors::Truecolor => ColorMode::TrueColor,
            Colors::Ansi256 => ColorMode::Ansi256,
        }
    }
}

/// `--cmap`: one of the colour maps' names (by hand rather than `ValueEnum`, as voxbox-core builds without clap).
fn colormaps() -> impl clap::builder::TypedValueParser<Value = Colormap> {
    use clap::builder::TypedValueParser;
    clap::builder::PossibleValuesParser::new(Colormap::ALL.map(Colormap::name))
        .map(|s| Colormap::ALL.into_iter().find(|c| c.name() == s).unwrap_or(Colormap::Gray))
}

/// `X,Y,Z` in mm, or `vox:I,J,K` voxel indices.
pub fn parse_at(s: &str) -> Result<At, String> {
    voxbox_core::link::parse_at(s)
}

pub fn parse_overlay(s: &str) -> Result<LayerSpec, String> {
    LayerSpec::parse(s, Kind::Scalar)
}

pub fn parse_labels(s: &str) -> Result<LayerSpec, String> {
    LayerSpec::parse(s, Kind::Labels)
}

pub fn parse_snapshot(s: &str) -> Result<voxbox_core::snapshot::Spec, String> {
    voxbox_core::snapshot::Spec::parse(s)
}

/// `LO,HI` with LO < HI.
pub fn parse_window(s: &str) -> Result<(f32, f32), String> {
    voxbox_core::link::parse_window(s)
}

/// `--fps`: a number of volumes per second within `PLAY_FPS_RANGE`, negative for backward.
pub fn parse_fps(s: &str) -> Result<f64, String> {
    let (lo, hi) = voxbox_core::app::PLAY_FPS_RANGE;
    match s.parse::<f64>() {
        Ok(f) if (lo..=hi).contains(&f.abs()) => Ok(f),
        Ok(_) => Err(format!("must be from {lo} to {hi}, or -{hi} to -{lo} to play backward")),
        Err(_) => Err(format!("`{s}` is not a number")),
    }
}
