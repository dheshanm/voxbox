//! Slices saved as images: `--snapshot` and the viewer's `S` key.
//!
//! `--snapshot` draws one slice of one plane, coloured and composited with its layers exactly as the viewer draws it,
//! but without the crosshair, orientation letters or overview box. It is drawn at the volume's own resolution: square
//! pixels of the finer in-plane voxel size (so anisotropic voxels keep their physical proportions), one per voxel
//! unless `scale=` enlarges them.
//!
//! `S` saves what a pane shows instead (its part of the slice, colours, layers, crosshair) at a resolution of its own:
//! crisp voxels, at least as many pixels as the screen and at least `VIEW_LONG`, whatever the terminal.
//!
//! A lightbox (`--snapshot …:lightbox`, or `S` in the lightbox view) is a grid of evenly spaced slices of one plane,
//! each drawn as `--snapshot` draws one, with its slice number in its corner.

#[cfg(feature = "tui")]
use std::io::Write;
use std::path::{Path, PathBuf};

use image::RgbImage;
#[cfg(feature = "tui")]
use ratatui::layout::Rect;
#[cfg(feature = "tui")]
use ratatui::style::Color;

use crate::app::App;
use crate::render::Plane;
#[cfg(feature = "tui")]
use crate::render::cmap::{self, ColorMode};
#[cfg(feature = "tui")]
use crate::render::gfx::Gfx;
use crate::render::gfx::{self, Look, Marks};
#[cfg(feature = "tui")]
use crate::render::halfblock;
use crate::render::layer::Overlay;
use crate::render::lightbox;
use crate::render::raster::Raster;
use crate::render::slice;
use crate::render::view::{Frame, Region};
use crate::vol::Volume;

/// The longer side never exceeds this many pixels (`scale=` is lowered to fit).
pub const MAX_LONG: f64 = 8192.0;
/// Most `scale=` accepts.
pub const MAX_SCALE: u32 = 64;

/// Where a `--snapshot` goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A PNG file; the name may hold `{stem}`, `{plane}`, `{slice}` and `{vol}`.
    File(String),
    /// `-`: drawn in the terminal, or PNG bytes when stdout is not a terminal.
    Stdout,
}

/// One `--snapshot OUT[:OPTS]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub out: Target,
    pub plane: Plane,
    /// The slice along the plane's normal, counted from 1 as the pane titles count (None: through the cursor).
    pub slice: Option<usize>,
    /// Pixels per voxel (along the finer voxel size).
    pub scale: u32,
    pub radiological: bool,
    /// A lightbox of many slices instead of one.
    pub lightbox: Option<Lightbox>,
}

/// `lightbox[=N],cols=C,full`: how many slices (None: as many as suit the terminal for `-`, else
/// `lightbox::DEFAULT_N`), in how many columns (None: about square), over which range (`full`: every slice, not only
/// those with data).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lightbox {
    pub n: Option<usize>,
    pub cols: Option<usize>,
    pub full: bool,
}

impl Spec {
    /// `OUT[:plane=axial,slice=91,scale=2,radio]`. A last `:` part that isn't valid options is taken as part of the
    /// file name, unless it has an `=` (then the options were meant, and their error is reported).
    pub fn parse(s: &str) -> Result<Spec, String> {
        let split = s.rsplit_once(':');
        if let Some((out, opts)) = split
            && !out.is_empty()
            && let Ok(spec) = Self::with_options(out, opts)
        {
            return Ok(spec);
        }
        if let Some((out, opts)) = split
            && opts.contains('=')
        {
            return Self::with_options(out, opts);
        }
        Self::with_options(s, "")
    }

    fn with_options(out: &str, opts: &str) -> Result<Spec, String> {
        let out = match out {
            "" => return Err("needs a file to write (or - for the terminal)".into()),
            "-" => Target::Stdout,
            f => Target::File(f.to_string()),
        };
        let mut spec = Spec { out, plane: Plane::Axial, slice: None, scale: 1, radiological: false, lightbox: None };
        let (mut lb, mut cols, mut full) = (None, None, false);
        for opt in opts.split(',').map(str::trim).filter(|o| !o.is_empty()) {
            let (k, v) = opt.split_once('=').unwrap_or((opt, ""));
            match k {
                "plane" => spec.plane = parse_plane(v).ok_or(format!("plane={v}: axial, coronal or sagittal"))?,
                "slice" => {
                    spec.slice =
                        Some(v.parse().ok().filter(|&n| n >= 1).ok_or(format!("slice={v}: a slice number, from 1"))?)
                }
                "scale" => {
                    spec.scale = v
                        .parse()
                        .ok()
                        .filter(|n| (1..=MAX_SCALE).contains(n))
                        .ok_or(format!("scale={v}: a whole number from 1 to {MAX_SCALE}"))?
                }
                "radio" | "radiological" if v.is_empty() => spec.radiological = true,
                "lightbox" | "lb" if v.is_empty() => lb = Some(None),
                "lightbox" | "lb" => {
                    lb = Some(Some(
                        v.parse()
                            .ok()
                            .filter(|n| (1..=lightbox::MAX_N).contains(n))
                            .ok_or(format!("lightbox={v}: a number of slices from 1 to {}", lightbox::MAX_N))?,
                    ))
                }
                "cols" => {
                    cols = Some(
                        v.parse().ok().filter(|&n| n >= 1).ok_or(format!("cols={v}: a number of columns, from 1"))?,
                    )
                }
                "full" if v.is_empty() => full = true,
                _ => return Err(format!("unknown option '{opt}'")),
            }
        }
        match lb {
            Some(_) if spec.slice.is_some() => {
                return Err("slice= and lightbox can't be combined (a lightbox spreads its slices itself)".into());
            }
            Some(n) => spec.lightbox = Some(Lightbox { n, cols, full }),
            None if cols.is_some() || full => return Err("cols= and full go with lightbox".into()),
            None => {}
        }
        Ok(spec)
    }
}

/// `axial` / `coronal` / `sagittal`, their first letters or first three, or the pane numbers 1 2 3.
pub fn parse_plane(s: &str) -> Option<Plane> {
    match s.to_ascii_lowercase().as_str() {
        "axial" | "ax" | "a" | "1" => Some(Plane::Axial),
        "coronal" | "cor" | "c" | "2" => Some(Plane::Coronal),
        "sagittal" | "sag" | "s" | "3" => Some(Plane::Sagittal),
        _ => None,
    }
}

/// What to draw: a plane of the app's volume, at the app's cursor, volume, window, colour map and layers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub plane: Plane,
    /// The slice along the normal, from 0 (None: through the cursor).
    pub slice: Option<usize>,
    pub scale: u32,
    pub radiological: bool,
    /// A lightbox instead of one slice.
    pub lightbox: Option<Lightbox>,
    /// Drawn in the terminal: its size in cells and its cells' height / width, which decide how many slices a
    /// lightbox shows when it isn't told.
    pub term: Option<((u16, u16), f64)>,
}

impl View {
    /// The view a `--snapshot` asks for.
    pub fn of(spec: &Spec) -> View {
        View {
            plane: spec.plane,
            slice: spec.slice.map(|n| n - 1),
            scale: spec.scale,
            radiological: spec.radiological,
            lightbox: spec.lightbox,
            term: None,
        }
    }

    /// The slice number for file names (`{slice}`), counted from 1; None for a lightbox.
    pub fn slice_name(&self, app: &App) -> Option<usize> {
        self.lightbox.is_none().then(|| self.number(app))
    }

    /// The canonical position the slice goes through.
    fn position(&self, app: &App) -> [usize; 3] {
        let mut c = app.cursor;
        if let Some(n) = self.slice {
            c[self.plane.normal()] = n;
        }
        c
    }

    /// The slice number, counted from 1 (as in the pane titles and file names).
    pub fn number(&self, app: &App) -> usize {
        self.position(app)[self.plane.normal()] + 1
    }
}

/// The canvas for `region` of a slice whose voxels are `sx`×`sy` mm: square pixels of the finer voxel size, `scale`
/// per voxel, the longer side never more than `MAX_LONG`. Also the enlargement used.
pub fn canvas(region: Region, sx: f64, sy: f64, scale: u32) -> ((usize, usize), f64) {
    let p = sx.min(sy);
    let (bw, bh) = (region.width() * sx / p, region.height() * sy / p);
    let long = bw.max(bh).max(1e-9);
    let s = f64::from(scale).min(MAX_LONG / long);
    let px = |b: f64| ((b * s).round() as usize).max(1);
    ((px(bw), px(bh)), s)
}

/// The slice `v` asks for, drawn as the viewer draws it (layers included), without crosshair or marks; or its
/// lightbox.
pub fn render(app: &App, v: &View) -> Result<RgbImage, String> {
    let vol = app.vol.as_deref().ok_or("no image loaded")?;
    if let Some(lb) = v.lightbox {
        let (slices, cols) = lightbox_slices(vol, v.plane, app.t, lb, v.term);
        return lightbox_image(app, v.plane, &slices, cols, v.scale, v.radiological);
    }
    let n = v.plane.normal();
    let pos = v.position(app);
    if pos[n] >= vol.canon.dims[n] {
        return Err(format!("slice={}: {} has {} slices", pos[n] + 1, v.plane.title(), vol.canon.dims[n]));
    }
    let s = slice::extract(vol, v.plane, pos, app.t, v.radiological);
    let region = Region { x0: 0.0, x1: s.w as f64, y0: 0.0, y1: s.h as f64 };
    let ((cw, ch), scale) = canvas(region, s.sx, s.sy, v.scale);
    let mut r = Raster::new(&s, region, cw, ch, app.window, app.cmap, app.smooth);
    if let Some(o) = overlay(app, vol, v.plane, pos, v.radiological) {
        // label outlines about a voxel thick
        r.composite(&o, (scale.round() as i64).max(1));
    }
    Ok(gfx::to_image(&r))
}

/// The slices of `plane` a `--snapshot` lightbox shows, and in how many columns: spread over the slices with data
/// (all of them with `full`), as many as `lb` asks for, or as fit the terminal (`term`), or `lightbox::DEFAULT_N`.
pub fn lightbox_slices(
    vol: &Volume,
    plane: Plane,
    t: usize,
    lb: Lightbox,
    term: Option<((u16, u16), f64)>,
) -> (Vec<usize>, usize) {
    let ext = if lb.full { None } else { lightbox::extent(vol, t) };
    let (lo, hi) = lightbox::range(vol, plane, ext, lb.full);
    let avail = hi - lo + 1;
    let aspect = mm_aspect(vol, plane);
    let (n, cols) = match (lb.n, term) {
        (Some(n), _) => (n.min(avail), lb.cols),
        // a picture in the terminal: as many tiles as suit its size, numbers drawn on them (no label rows)
        (None, Some((area, cell_hw))) => {
            let g = lightbox::fit(
                area,
                aspect / cell_hw.max(0.1),
                0,
                0,
                lightbox::MIN_TILE_COLS,
                lb.cols.map(|c| c.min(u16::MAX as usize) as u16),
                avail,
            );
            (g.n, Some(g.cols as usize))
        }
        (None, None) => (lightbox::DEFAULT_N.min(avail), lb.cols),
    };
    let cols = cols.unwrap_or_else(|| lightbox::default_cols(n, aspect)).clamp(1, n.max(1));
    (lightbox::spread(lo, hi, n), cols)
}

/// A slice of `plane`'s height / width in mm.
pub fn mm_aspect(vol: &Volume, plane: Plane) -> f64 {
    let (ax, ay) = plane.axes();
    let c = &vol.canon;
    (c.dims[ay] as f64 * c.spacing[ay]) / (c.dims[ax] as f64 * c.spacing[ax]).max(1e-9)
}

/// Pixels per voxel for a lightbox `S` saves: whole, enough for `VIEW_LONG` across `cols` tiles.
pub fn lightbox_scale(vol: &Volume, plane: Plane, cols: usize) -> u32 {
    let (ax, ay) = plane.axes();
    let c = &vol.canon;
    let p = c.spacing[ax].min(c.spacing[ay]);
    let across = cols.max(1) as f64 * c.dims[ax] as f64 * c.spacing[ax] / p;
    ((VIEW_LONG / across.max(1e-9)).ceil() as u32).clamp(1, MAX_SCALE)
}

/// `slices` of `plane` (through the cursor otherwise) in a grid of `cols` columns, filled row by row: each drawn as
/// `render` draws one, at `scale` pixels per voxel (lowered so the long side stays within `MAX_LONG`), with its
/// slice number (from 1) in its top-left corner, black between.
pub fn lightbox_image(
    app: &App,
    plane: Plane,
    slices: &[usize],
    cols: usize,
    scale: u32,
    radiological: bool,
) -> Result<RgbImage, String> {
    let vol = app.vol.as_deref().ok_or("no image loaded")?;
    let n = plane.normal();
    if slices.is_empty() {
        return Err("no slices to show".into());
    }
    if let Some(&s) = slices.iter().find(|&&s| s >= vol.canon.dims[n]) {
        return Err(format!("slice {}: {} has {} slices", s + 1, plane.title(), vol.canon.dims[n]));
    }
    let cols = cols.clamp(1, slices.len());
    let rows = slices.len().div_ceil(cols);
    let (ax, ay) = plane.axes();
    let (w, h, sx, sy) = (vol.canon.dims[ax], vol.canon.dims[ay], vol.canon.spacing[ax], vol.canon.spacing[ay]);
    // one voxel of the finer spacing per pixel at scale 1, as `canvas`; the gaps are counted at their widest
    let p = sx.min(sy);
    let (bw, bh) = (w as f64 * sx / p, h as f64 * sy / p);
    let g_max = scale.max(2) as f64;
    let room_w = (MAX_LONG - (cols + 1) as f64 * g_max) / (cols as f64 * bw);
    let room_h = (MAX_LONG - (rows + 1) as f64 * g_max) / (rows as f64 * bh);
    let k = f64::from(scale).min(room_w).min(room_h).max(1e-3);
    let (tw, th) = (((bw * k).round() as u32).max(1), ((bh * k).round() as u32).max(1));
    let gap = (k.round() as u32).max(2);
    let (iw, ih) = (cols as u32 * (tw + gap) + gap, rows as u32 * (th + gap) + gap);
    let mut img = RgbImage::new(iw, ih);
    let region = Region { x0: 0.0, x1: w as f64, y0: 0.0, y1: h as f64 };
    let label_scale = (tw / 80).max(1);
    for (i, &sl) in slices.iter().enumerate() {
        let mut pos = app.cursor;
        pos[n] = sl;
        let s = slice::extract(vol, plane, pos, app.t, radiological);
        let mut r = Raster::new(&s, region, tw as usize, th as usize, app.window, app.cmap, app.smooth);
        if let Some(o) = overlay(app, vol, plane, pos, radiological) {
            r.composite(&o, (k.round() as i64).max(1));
        }
        let tile = gfx::to_image(&r);
        let (x, y) = (gap + (i % cols) as u32 * (tw + gap), gap + (i / cols) as u32 * (th + gap));
        image::imageops::replace(&mut img, &tile, x as i64, y as i64);
        lightbox::text(&mut img, x, y, &(sl + 1).to_string(), [235, 235, 235], [0, 0, 0], label_scale);
    }
    Ok(img)
}

/// The app's layers over a slice of `plane` through `pos`, if there is anything to composite.
fn overlay<'a>(
    app: &'a App,
    vol: &'a Volume,
    plane: Plane,
    pos: [usize; 3],
    radiological: bool,
) -> Option<Overlay<'a>> {
    (!app.layers.is_empty() || !app.layers.base().is_plain()).then(|| Overlay {
        base: vol,
        layers: app.layers.list(),
        base_style: app.layers.base(),
        plane,
        cursor: pos,
        t: app.t,
        radiological,
        smooth: app.smooth,
    })
}

/// A pane's view (`S`): the part of the slice it shows (`region`, on the canvas it was last drawn on, `frame`), with
/// its colours, layers and crosshair, drawn at a resolution of its own rather than the terminal's. Each voxel becomes
/// a whole number of square pixels (a crisp block, or bilinear with `smooth`), at least as many as the screen showed
/// and enough for `VIEW_LONG` on the long side, so half blocks save as well as images. The black margin around the
/// slice (where the pane's shape differs from it) is left out.
pub fn pane_image(app: &App, plane: Plane, frame: Frame, region: Region) -> Result<RgbImage, String> {
    let vol = app.vol.as_deref().ok_or("no image loaded")?;
    let s = slice::extract(vol, plane, app.cursor, app.t, app.radiological);
    let (w, h) = (s.w as f64, s.h as f64);
    let part = Region { x0: region.x0.max(0.0), x1: region.x1.min(w), y0: region.y0.max(0.0), y1: region.y1.min(h) };
    if part.width() <= 0.0 || part.height() <= 0.0 || region.width() <= 0.0 || region.height() <= 0.0 {
        return Err("the slice is not on screen".into());
    }
    let k = view_scale(frame, region, part, s.sx, s.sy);
    let ((cw, ch), _) = canvas(part, s.sx, s.sy, k);
    let look = Look { window: app.window, cmap: app.cmap, smooth: app.smooth };
    let cursor = app.crosshair.then(|| plane.cursor_xy(vol.canon.dims, app.cursor, app.radiological));
    let cross_colors = Some(app.cmap.cross_colors(plane, app.plane_colors));
    let marks = Marks { cursor, cross_colors, overview: None, jump: None };
    let o = overlay(app, vol, plane, app.cursor, app.radiological);
    // lines (crosshair, label outlines) as heavy for the picture's size as on a pane: ~1 px per 600
    let th = (cw.max(ch) as f64 / 600.0).round().max(1.0) as u16;
    Ok(gfx::paint_with(&s, (cw, ch), part, look, marks, o.as_ref(), th * 8))
}

/// `S` saves at least this many pixels on the long side.
pub const VIEW_LONG: f64 = 1024.0;

/// Pixels per voxel for `S`: whole, at least the screen's (the pane's pixels over `part` of the `region` it showed,
/// counting the half-block pixel aspect), and enough for `VIEW_LONG` on the long side.
pub fn view_scale(frame: Frame, region: Region, part: Region, sx: f64, sy: f64) -> u32 {
    let screen_w = part.width() / region.width() * frame.cw as f64;
    let screen_h = part.height() / region.height() * frame.ch as f64 * frame.pa;
    // the long side at one pixel per voxel, before rounding (a zoomed region rarely ends on whole voxels)
    let p = sx.min(sy);
    let base = (part.width() * sx / p).max(part.height() * sy / p).max(1e-9);
    let want = VIEW_LONG.max(screen_w.max(screen_h));
    (want / base).ceil().max(1.0) as u32
}

/// The image file's name without its extension (`sub-01_T1w` for `sub-01_T1w.nii.gz`).
pub fn stem(vol: &Volume) -> String {
    crate::vol::sidecar::stem(&vol.path)
        .or_else(|| vol.path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "snapshot".into())
}

/// `{stem}`, `{plane}`, `{slice}` and `{vol}` in a `--snapshot` file name filled in; a lightbox (`slice` None) has
/// `lightbox` for its slice.
pub fn fill(template: &str, stem: &str, plane: Plane, slice: Option<usize>, vol: usize) -> String {
    template
        .replace("{stem}", stem)
        .replace("{plane}", &plane.title().to_lowercase())
        .replace("{slice}", &slice.map_or_else(|| "lightbox".into(), |s| format!("{s:03}")))
        .replace("{vol}", &vol.to_string())
}

/// The viewer's file name for a snapshot: `sub-01_T1w_axial_091.png`, with `_t5` for volume 5 of a 4D series and
/// `_zoom` for the zoomed view's region.
pub fn default_name(stem: &str, plane: Plane, slice: usize, t: Option<usize>, zoom: bool) -> String {
    let t = t.map(|t| format!("_t{t}")).unwrap_or_default();
    let z = if zoom { "_zoom" } else { "" };
    format!("{stem}_{}_{slice:03}{t}{z}.png", plane.title().to_lowercase())
}

/// The viewer's file name for a lightbox: `sub-01_T1w_axial_lightbox.png`, with `_t5` for volume 5.
pub fn lightbox_name(stem: &str, plane: Plane, t: Option<usize>) -> String {
    let t = t.map(|t| format!("_t{t}")).unwrap_or_default();
    format!("{stem}_{}_lightbox{t}.png", plane.title().to_lowercase())
}

/// `dir/name`, or `name-2`, `name-3`, … before the extension if that exists already.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !crate::vfs::exists(&first) {
        return first;
    }
    let (base, ext) = name.rsplit_once('.').map_or((name, String::new()), |(b, e)| (b, format!(".{e}")));
    (2..).map(|i| dir.join(format!("{base}-{i}{ext}"))).find(|p| !crate::vfs::exists(p)).expect("some name is free")
}

pub fn png(img: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Write `img` as a PNG, making the directories it goes in.
pub fn save(img: &RgbImage, path: &Path) -> Result<(), String> {
    crate::vfs::write(path, png(img)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// Draws snapshots (`--snapshot -`) in the terminal, below the shell prompt, where they stay in the scrollback.
#[cfg(feature = "tui")]
pub struct Printer {
    /// The terminal's image protocol, if it has one; otherwise half blocks.
    pub gfx: Option<Gfx>,
    pub mode: ColorMode,
    /// Font cell height / width (for half blocks).
    pub cell_aspect: f64,
}

#[cfg(feature = "tui")]
impl Printer {
    /// The cells an image may take (as `print` leaves them) and their height / width, if the terminal says.
    pub fn area(&self) -> Option<((u16, u16), f64)> {
        let (cols, rows) = crossterm::terminal::size().ok()?;
        let hw = match &self.gfx {
            Some(g) => {
                let (fw, fh) = g.font();
                f64::from(fh) / f64::from(fw.max(1))
            }
            None => self.cell_aspect,
        };
        Some(((cols.max(1), rows.saturating_sub(2).max(1)), hw))
    }

    /// Draw `img` as large as the terminal allows (keeping a line for the prompt) and move the cursor below it.
    pub fn print(&self, img: &RgbImage) -> std::io::Result<()> {
        use ratatui::backend::CrosstermBackend;
        use ratatui::{Terminal, TerminalOptions, Viewport};

        let (cols, rows) = crossterm::terminal::size()?;
        let area = Rect::new(0, 0, cols.max(1), rows.saturating_sub(2).max(1));
        let image = self.gfx.as_ref().and_then(|g| g.inline(img, area));
        let (rect, cells) = match &image {
            Some((rect, _)) => (*rect, Vec::new()),
            None => half_blocks(img, area, self.cell_aspect, self.mode),
        };
        crossterm::terminal::enable_raw_mode()?;
        let res = (|| {
            let opts = TerminalOptions { viewport: Viewport::Inline(rect.height) };
            let mut term = Terminal::with_options(CrosstermBackend::new(std::io::stdout()), opts)?;
            let done = term.draw(|f| {
                let a = f.area();
                let r = Rect::new(a.x, a.y, rect.width.min(a.width), rect.height.min(a.height));
                match &image {
                    Some((_, p)) => f.render_widget(ratatui_image::Image::new(p), r),
                    None => halfblock::put(&cells, r, f.buffer_mut()),
                }
            })?;
            // on the image's last row: the newline below then leaves the cursor under it
            let bottom = done.area.bottom().saturating_sub(1);
            term.set_cursor_position((0, bottom))?;
            term.show_cursor()
        })();
        crossterm::terminal::disable_raw_mode()?;
        res?;
        let mut out = std::io::stdout();
        writeln!(out)?;
        out.flush()
    }
}

/// `img` resized to fit `area` as half blocks (two pixels per cell, each `cell_aspect / 2` times as tall as wide):
/// the cells it takes, at the top left of `area`, and their pixels.
#[cfg(feature = "tui")]
fn half_blocks(img: &RgbImage, area: Rect, cell_aspect: f64, mode: ColorMode) -> (Rect, Vec<Option<Color>>) {
    let pa = cell_aspect / 2.0;
    let (iw, ih) = (img.width().max(1) as f64, img.height().max(1) as f64);
    let (cols, rows) = (area.width.max(1) as f64, area.height.max(1) as f64);
    let s = (cols / iw).min(2.0 * rows * pa / ih);
    let dw = (iw * s).round().clamp(1.0, cols) as u32;
    let dh = (ih * s / pa).round().clamp(1.0, 2.0 * rows) as u32;
    let fitted = image::imageops::resize(img, dw, dh, image::imageops::FilterType::Triangle);
    let rows = dh.div_ceil(2);
    let mut px = vec![None; dw as usize * rows as usize * 2];
    for (x, y, p) in fitted.enumerate_pixels() {
        px[y as usize * dw as usize + x as usize] = Some(cmap::term_color(p.0, mode));
    }
    (Rect::new(area.x, area.y, dw as u16, rows as u16), px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let s = Spec::parse("out.png:plane=cor,slice=91,scale=3,radio").unwrap();
        assert_eq!(s.out, Target::File("out.png".into()));
        assert_eq!((s.plane, s.slice, s.scale, s.radiological), (Plane::Coronal, Some(91), 3, true));
        let s = Spec::parse("-:plane=3").unwrap();
        assert_eq!((s.out, s.plane), (Target::Stdout, Plane::Sagittal));
        let s = Spec::parse("qc/{stem}.png").unwrap();
        assert_eq!((s.out, s.plane, s.slice, s.scale), (Target::File("qc/{stem}.png".into()), Plane::Axial, None, 1));
        // a colon that isn't options belongs to the name
        assert_eq!(Spec::parse("a:b.png").unwrap().out, Target::File("a:b.png".into()));
        for bad in ["", ":plane=axial", "x.png:plane=oblique", "x.png:slice=0", "x.png:scale=0", "x.png:scale=65"] {
            assert!(Spec::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Spec::parse("x.png:slice=x").unwrap_err().contains("slice=x"));
        assert_eq!(Spec::parse("x.png:plane=cor").unwrap().lightbox, None);
    }

    #[test]
    fn lightbox_options() {
        let s = Spec::parse("lb.png:plane=sag,lightbox").unwrap();
        assert_eq!((s.plane, s.lightbox), (Plane::Sagittal, Some(Lightbox::default())));
        let s = Spec::parse("-:lightbox=12,cols=4,full,scale=2").unwrap();
        assert_eq!(s.lightbox, Some(Lightbox { n: Some(12), cols: Some(4), full: true }));
        assert_eq!((s.out, s.scale), (Target::Stdout, 2));
        for bad in ["x.png:lightbox=0", "x.png:lightbox=257", "x.png:cols=4", "x.png:lightbox,cols=0"] {
            assert!(Spec::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Spec::parse("x.png:lightbox,slice=3").unwrap_err().contains("can't be combined"));
    }

    #[test]
    fn canvas_keeps_millimetre_proportions() {
        let r = Region { x0: 0.0, x1: 100.0, y0: 0.0, y1: 50.0 };
        // 1×2 mm voxels: 100×100 mm, square
        assert_eq!(canvas(r, 1.0, 2.0, 1), ((100, 100), 1.0));
        assert_eq!(canvas(r, 1.0, 2.0, 3).0, (300, 300));
        assert_eq!(canvas(r, 1.0, 1.0, 1), ((100, 50), 1.0));
        // never more than MAX_LONG
        let wide = Region { x1: 200.0, y1: 100.0, ..r };
        assert_eq!(canvas(wide, 1.0, 1.0, 64).0, (8192, 4096));
    }

    #[test]
    fn half_blocks_fit_the_terminal_in_proportion() {
        // 2:1 cells make square half-block pixels: a 400×200 image in 80×20 cells is 80×40 pixels, 20 rows
        let img = RgbImage::new(400, 200);
        let (r, px) = half_blocks(&img, Rect::new(0, 0, 80, 20), 2.0, ColorMode::TrueColor);
        assert_eq!((r.width, r.height, px.len()), (80, 20, 80 * 40));
        // a tall image in a wide terminal: limited by the rows
        let img = RgbImage::new(100, 300);
        let (r, _) = half_blocks(&img, Rect::new(0, 0, 200, 30), 2.0, ColorMode::TrueColor);
        assert_eq!((r.width, r.height), (20, 30));
    }

    #[test]
    fn names() {
        assert_eq!(
            fill("qc/{stem}_{plane}_{slice}_{vol}.png", "s1", Plane::Sagittal, Some(7), 2),
            "qc/s1_sagittal_007_2.png"
        );
        assert_eq!(fill("{stem}_{plane}_{slice}.png", "s1", Plane::Axial, None, 0), "s1_axial_lightbox.png");
        assert_eq!(lightbox_name("s1", Plane::Coronal, Some(3)), "s1_coronal_lightbox_t3.png");
        assert_eq!(default_name("s1", Plane::Axial, 91, None, false), "s1_axial_091.png");
        assert_eq!(default_name("s1", Plane::Coronal, 120, Some(3), true), "s1_coronal_120_t3_zoom.png");
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_path(dir.path(), "a.png"), dir.path().join("a.png"));
        std::fs::write(dir.path().join("a.png"), b"").unwrap();
        std::fs::write(dir.path().join("a-2.png"), b"").unwrap();
        assert_eq!(free_path(dir.path(), "a.png"), dir.path().join("a-3.png"));
    }
}
