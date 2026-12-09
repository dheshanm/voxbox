//! Application state, keys and mouse. Drawing lives in `ui`; loading in `load`.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

use crate::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::{Action, MENUS, MenuOpen};
use crate::load::{Loading, Msg};
use crate::render::Plane;
use crate::render::cmap::{ColorMode, Colormap, Window};
use crate::render::gfx::Gfx;
use crate::render::jump::JumpGrid;
use crate::render::layer::{Kind, Layer, LayerSpec, LayerT, Layers, Style};
use crate::render::view::{Frame, Region};
use crate::snapshot;
use crate::vol::Volume;

/// What the metadata panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meta {
    Header,
    Sidecar,
    Layers,
}

impl Meta {
    fn index(self) -> usize {
        self as usize
    }
}

/// Where a slice's content sits on screen, in (fractional) cell units, and its size in voxels. Recorded while
/// drawing so mouse positions can be mapped back to voxels, whichever renderer drew it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageGeom {
    pub x0: f64,
    pub y0: f64,
    pub w: f64,
    pub h: f64,
    pub sw: usize,
    pub sh: usize,
}

impl ImageGeom {
    /// Continuous slice coordinates (display orientation) at the centre of cell (col, row); not clamped.
    pub fn point(&self, col: u16, row: u16) -> (f64, f64) {
        ((col as f64 + 0.5 - self.x0) / self.w * self.sw as f64, (row as f64 + 0.5 - self.y0) / self.h * self.sh as f64)
    }

    /// Slice voxels per cell (x, y).
    pub fn voxels_per_cell(&self) -> (f64, f64) {
        (self.sw as f64 / self.w, self.sh as f64 / self.h)
    }

    /// Slice voxel under cell (col, row), clamped to the slice (so clicks just outside the image hit its edge).
    pub fn voxel(&self, col: u16, row: u16) -> (usize, usize) {
        let fx = ((col as f64 + 0.5 - self.x0) / self.w).clamp(0.0, 0.999_999);
        let fy = ((row as f64 + 0.5 - self.y0) / self.h).clamp(0.0, 0.999_999);
        ((fx * self.sw as f64) as usize, (fy * self.sh as f64) as usize)
    }
}

/// One view of the zoom screen as last drawn: its pane, where the slice is, and how it maps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewHit {
    pub plane: Plane,
    pub pane: Rect,
    pub geom: ImageGeom,
    pub frame: Frame,
    pub region: Region,
}

/// Zoom state of one plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// 1 = the whole slice fits the view.
    pub factor: f64,
    /// View centre in canonical voxel coordinates along the plane's (x, y) axes (continuous; 0.5 = centre of voxel
    /// 0), so it stays on the same anatomy when the display is mirrored. None = slice centre.
    pub center: Option<(f64, f64)>,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom { factor: 1.0, center: None }
    }
}

/// The lightbox (`m`): many evenly spaced slices of the active plane at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lightbox {
    /// Columns of tiles (`+` / `-`); None: as many as keep tiles a useful size (`0`).
    pub cols: Option<u16>,
}

/// What fills the screen: the panes, the zoom view (on the active plane) or the lightbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Panes,
    Zoom,
    Lightbox,
}

/// Screen regions from the last frame, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct Hits {
    /// Zoom view: the big view and the overview thumbnail.
    pub zoom_main: Option<ViewHit>,
    pub zoom_thumb: Option<ViewHit>,
    /// Each pane's whole rectangle (border included) and its image geometry.
    pub panes: Vec<(Plane, Rect, Option<ImageGeom>)>,
    /// Each pane's image as drawn: its canvas (pixels and pixel aspect) and the slice region on it (`S` saves it).
    pub shown: Vec<(Plane, Frame, Region)>,
    /// Jump mode's magnifier, when open: its whole rectangle and its image geometry (of the jump plane).
    pub jump_mag: Option<(Rect, ImageGeom)>,
    /// The layer strip's thumbnails: the layer selection each shows (0: the base), its plane, its image's cells and
    /// geometry.
    pub strip: Vec<(usize, Plane, Rect, ImageGeom)>,
    /// The layer strip's labels, over each image's thumbnails: (layer selection, where).
    pub strip_labels: Vec<(usize, Rect)>,
    /// The lightbox's tiles in order: the slice each shows (along the active plane's normal), its image's cells and
    /// geometry; and how many columns they are in.
    pub tiles: Vec<(usize, Rect, ImageGeom)>,
    pub lb_cols: u16,
    /// The most columns `-` can ask for there (tiles no narrower than `lightbox::MIN_TILE_COLS_MANUAL`, no more
    /// columns than slices).
    pub lb_max_cols: u16,
    pub panel: Option<Rect>,
    /// The panel's clickable tabs (on its top border).
    pub panel_tabs: Vec<(Meta, Rect)>,
    /// Largest useful scroll offset of the panel's current content.
    pub panel_max: usize,
    /// The time-series plot, if drawn.
    pub ts: Option<TsHit>,
    /// The gradients strip under it, if drawn (the same columns as the plot).
    pub grad: Option<TsHit>,
    /// Rows of the layers panel: (layer selection, screen row).
    pub layer_rows: Vec<(usize, u16)>,
    /// The same lines by stack row (0: the top line pair): (stack row, screen row). Rows stay put while a drag
    /// reorders the images in them.
    pub layer_stack: Vec<(usize, u16)>,
    /// The show / hide dot of each layers panel row: (layer selection, where).
    pub layer_dots: Vec<(usize, Rect)>,
    /// Key hints the mouse can click (footer, picker, panel): where, and the key a click sends. Only the topmost
    /// layer's: the picker and the go-to prompt replace the others while open.
    pub keys: Vec<crate::ui::keys::KeyHit>,
    /// The picker's visible rows: (row index into `browse_rows` / `picker_matches`, where).
    pub picker_rows: Vec<(usize, Rect)>,
    /// The picker title's folder names (browsing): the folder a click goes to, and where.
    pub picker_crumbs: Vec<(PathBuf, Rect)>,
    /// The window box under the layers panel, if drawn.
    pub win: Option<WinHit>,
    /// The colour map and window in the header line (a click opens the window box).
    pub header_window: Option<Rect>,
    /// The menubar's titles: where, and which menu (`action::MENUS`).
    pub menu_titles: Vec<(Rect, usize)>,
    /// The open menu's rows: where, and which row.
    pub menu_items: Vec<(Rect, usize)>,
    /// The open menu's box (while it is open, nothing else is clickable).
    pub menu_drop: Option<Rect>,
}

impl Hits {
    /// The clickable spot under (col, row) that shows a hover highlight, if any.
    pub fn hover_at(&self, col: u16, row: u16) -> Option<Rect> {
        let pos = (col, row).into();
        let titles = self.menu_titles.iter().map(|t| t.0);
        if self.menu_drop.is_some() {
            // a menu is open: its own rows show the highlight; only the other titles light up
            return titles.clone().find(|r| r.contains(pos));
        }
        titles
            .chain(self.keys.iter().map(|k| k.0))
            .chain(self.picker_crumbs.iter().map(|c| c.1))
            .chain(self.layer_dots.iter().map(|d| d.1))
            .chain(self.strip_labels.iter().map(|l| l.1))
            .chain(self.win.iter().flat_map(|w| w.fields.iter().map(|f| f.1)))
            .chain(self.header_window)
            .find(|r| r.contains(pos))
    }
}

/// The image the time-series plot and gradients strip show (`App::series_src`).
#[derive(Clone, Copy)]
pub struct Series<'a> {
    pub vol: &'a Volume,
    /// The volume of it shown now.
    pub t: usize,
    /// The cursor in its own canonical voxels; None when the cursor is outside it (a layer on another grid).
    pub voxel: Option<[usize; 3]>,
    /// Index into `layers`; None for the base.
    pub layer: Option<usize>,
}

/// Where the time-series plot's graph sits: volume `t` is drawn at column `x + (t + 0.5) / nt * width`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TsHit {
    /// The whole plot panel (border included).
    pub panel: Rect,
    /// The graph area inside it.
    pub graph: Rect,
    pub nt: usize,
}

impl TsHit {
    /// The volume under column `col` (clamped to the series).
    pub fn volume_at(&self, col: u16) -> usize {
        let w = self.graph.width.max(1) as f64;
        let f = (col as f64 + 0.5 - self.graph.x as f64) / w;
        ((f * self.nt as f64).floor().max(0.0) as usize).min(self.nt.saturating_sub(1))
    }
}

/// Smallest image area (rows) that gets a time-series plot under it.
pub const TS_MIN_AREA: u16 = 20;
/// Smallest image area (rows) that also gets the gradients strip under the plot.
pub const GRAD_MIN_AREA: u16 = 26;

/// Two clicks this close in time (and place) are a double-click.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// A mouse drag in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// Left button: move the cursor within this pane.
    Cursor(Plane),
    /// Right button: window/level, from where the drag started.
    Window { col: u16, row: u16, start: Window },
    /// Left button in the zoomed view: pans once it moves; a release without movement is a click (cursor).
    Pan { col: u16, row: u16, start: (f64, f64), moved: bool },
    /// Left button on the overview: the box follows the pointer.
    Overview,
    /// Left button on a lightbox tile (`Hits::tiles[i]`): the cursor follows the pointer on that slice.
    Tile(usize),
    /// Left button on the layer strip's thumbnail of image `.0` (a layer selection) in plane `.1`, once both are
    /// current: the cursor follows the pointer.
    Thumb(usize, Plane),
    /// Left button on the time-series plot: the volume follows the pointer.
    Volume,
    /// Left button on a layers panel row: the selected image moves through the stack to the row under the pointer.
    Layer,
    /// Left button on the window box's track: one end of the window (`hi`: the upper) follows the pointer, mapped
    /// through the track as it was when the drag began (the track's axis widens to show the window).
    WinEdge { hi: bool, track: Track },
    /// Left button inside the window on the track: the whole window moves with the pointer (level).
    WinShift { col: u16, start: Window, track: Track },
}

/// The fields of the window box, in the order ↑↓ visit them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WinField {
    #[default]
    Lo,
    Hi,
    Center,
    Width,
}

impl WinField {
    pub const ALL: [WinField; 4] = [WinField::Lo, WinField::Hi, WinField::Center, WinField::Width];

    pub fn name(self) -> &'static str {
        match self {
            WinField::Lo => "lo",
            WinField::Hi => "hi",
            WinField::Center => "centre",
            WinField::Width => "width",
        }
    }

    /// The field's value in window `w`.
    pub fn of(self, w: Window) -> f32 {
        match self {
            WinField::Lo => w.lo,
            WinField::Hi => w.hi,
            WinField::Center => w.center(),
            WinField::Width => w.width(),
        }
    }

    fn step(self, d: isize) -> WinField {
        let i = WinField::ALL.iter().position(|f| *f == self).unwrap_or(0) as isize;
        WinField::ALL[(i + d).rem_euclid(4) as usize]
    }
}

/// The window box under the layers panel: the field the keys change, a value being typed into it, and what was
/// wrong with the last one typed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WinEdit {
    pub field: WinField,
    pub typing: Option<String>,
    pub note: Option<String>,
}

/// The window box's track (histogram and colour ramp): where it is and the values its columns stand for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub rect: Rect,
    pub axis: (f32, f32),
}

impl Track {
    /// The value at the centre of column `col` (columns outside the track give values past its ends).
    pub fn value_at(&self, col: u16) -> f32 {
        let (a, b) = self.axis;
        a + (col as f32 + 0.5 - self.rect.x as f32) / self.rect.width.max(1) as f32 * (b - a)
    }

    /// The column showing value `v`, clamped to the track.
    pub fn col_of(&self, v: f32) -> u16 {
        let (a, b) = self.axis;
        let f = ((v - a) / (b - a) * self.rect.width as f32).floor();
        let last = self.rect.width.saturating_sub(1) as f32;
        self.rect.x + if f.is_nan() { 0.0 } else { f.clamp(0.0, last) } as u16
    }
}

/// The window box as last drawn, for the mouse.
#[derive(Debug, Clone, PartialEq)]
pub struct WinHit {
    /// The whole box, border included.
    pub area: Rect,
    /// The histogram and ramp (None in the compact box, or for a label map).
    pub track: Option<Track>,
    /// Each field's label and value.
    pub fields: Vec<(WinField, Rect)>,
}

/// The file picker (`o`, cold open, `a` and `T` in the layers panel): a list of files to filter (the session's, or
/// what a glob found), or a directory browser, read one directory at a time.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    pub query: String,
    /// Selected row of `App::picker_matches` (Files tab) or `App::browse_rows` (Browse tab).
    pub sel: usize,
    /// The outcome of the last path / glob (`true`: an error), shown under the input.
    pub note: Option<(String, bool)>,
    pub purpose: Purpose,
    pub tab: Tab,
    /// `AddLayer`: the files a typed glob (or `Ctrl-O`) found (None: the session's files). The session's own list
    /// is never changed from here.
    pub list: Option<Vec<PathBuf>>,
    pub browse: Browser,
    /// Files marked with Space (absolute, in the order marked), opened or added all at once by Enter. They stay
    /// while the browser moves between folders and tabs.
    pub marked: Vec<PathBuf>,
    /// The colour table chosen, being read by the host first (`App::want_read`); used once it's here (`on_read`).
    pub reading: Option<PathBuf>,
}

/// The go-to prompt (`:`): voxel indices typed in the footer row.
#[derive(Debug, Clone, Default)]
pub struct Goto {
    pub query: String,
    /// Why the last Enter was refused, shown beside the input.
    pub note: Option<String>,
}

/// Jump mode (`'`): a labelled grid over one view. Each label pressed moves the cursor there at once and narrows the
/// grid around it; [`App::tick`] ends it once no key has come for `App::jump_timeout`.
#[derive(Debug, Clone)]
pub struct Jump {
    /// The plane whose main view the grid is over.
    pub plane: Plane,
    pub grid: JumpGrid,
    /// The grid and the cursor before each pick, for Backspace.
    pub history: Vec<(JumpGrid, [usize; 3])>,
    /// The cursor before `'`, for Esc.
    pub origin: [usize; 3],
    /// When jump mode ends by itself; None until the first pick (the first grid waits).
    pub deadline: Option<web_time::Instant>,
}

/// How long jump mode waits for the next label after a pick (`--jump-timeout`).
pub const JUMP_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(5000);

/// Playback through the volumes of a 4D image (Space): the next volume comes up every `App::play_interval`,
/// looping back to the first after the last. [`App::tick`] steps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Play {
    /// When the next volume is due.
    pub next: web_time::Instant,
}

/// Volumes per second playback starts at (`--fps`).
pub const PLAY_FPS: f64 = 5.0;
/// The speeds `<` / `>` step through (volumes per second), each one way or the other: from the fastest backward,
/// through the slowest either way, to the fastest forward.
pub const PLAY_RATES: &[f64] = &[0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 30.0];
/// Slowest and fastest speed `--fps` takes (either way).
pub const PLAY_FPS_RANGE: (f64, f64) = (0.1, 60.0);

/// [`PLAY_RATES`] as signed rates, backward (negative) then forward, slowest backward to fastest forward.
fn play_ladder() -> impl DoubleEndedIterator<Item = f64> {
    PLAY_RATES.iter().rev().map(|r| -r).chain(PLAY_RATES.iter().copied())
}

/// The fastest rate of [`PLAY_RATES`].
pub fn play_max() -> f64 {
    PLAY_RATES[PLAY_RATES.len() - 1]
}

/// `I J K` or `I J K T` for the go-to prompt: whole numbers separated by commas or spaces. I, J, K are voxel
/// (slice) indices as stored in the file, T a volume index, all counted from 0.
pub fn parse_goto(s: &str) -> Result<([usize; 3], Option<usize>), String> {
    let v: Vec<usize> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|x| !x.is_empty())
        .map(|x| x.parse::<usize>().map_err(|_| format!("`{x}` is not a whole number, 0 or more")))
        .collect::<Result<_, _>>()?;
    match v[..] {
        [i, j, k] => Ok(([i, j, k], None)),
        [i, j, k, t] => Ok(([i, j, k], Some(t))),
        _ => Err(format!("expected i j k or i j k t, got {} numbers", v.len())),
    }
}

/// Which list the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    /// The session's files (or, adding a layer, what a glob found), filtered by the query.
    #[default]
    Files,
    /// One directory's entries, filtered by the query.
    Browse,
}

/// The picker's directory browser.
#[derive(Debug, Clone, Default)]
pub struct Browser {
    /// The directory shown (absolute).
    pub dir: PathBuf,
    /// Its entries; None while they are being read.
    pub entries: Option<Vec<crate::files::Entry>>,
    /// Why the directory could not be read.
    pub error: Option<String>,
    /// Id of the listing asked for last (`App::want_listing`); older listings are dropped.
    pub id: u64,
    /// Select this entry once the listing arrives (the directory we came up from).
    pub reselect: Option<PathBuf>,
}

/// A row of the directory browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// `..`: the parent directory.
    Parent,
    /// `Browser::entries[i]`.
    Entry(usize),
    /// Files from the user's computer, through the host's own chooser (the browser: `App::device_files`).
    Device(Device),
}

/// What the host's file chooser picks (`App::want_device`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Files,
    Folder,
}

/// What the picker's choice is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    /// Show this file (`o`).
    #[default]
    Open,
    /// Add it as a layer over the current image (`a` in the layers panel).
    AddLayer,
    /// Use it as the colour table of this labels layer (`layers[i]`; `T` in the layers panel).
    Lut(usize),
}

/// A layer being loaded.
pub struct LayerLoad {
    pub id: u64,
    pub spec: LayerSpec,
    /// Select the layer once loaded (layers added from the panel are; command-line ones are not).
    pub select: bool,
    /// Set by the main loop once the load has started.
    pub loading: Option<Loading>,
}

/// A start-up cursor position (`--at`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum At {
    /// World position in mm (scanner/template space).
    Mm([f64; 3]),
    /// Voxel (slice) indices i, j, k as stored in the file, as the status bar's `vox` shows them.
    Vox([usize; 3]),
}

/// Where to start once the volume has loaded (command-line options); unset fields keep the defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct Startup {
    /// Cursor at this position, moved to the nearest voxel inside the volume.
    pub at: Option<At>,
    /// Volume index (0-based), clamped to the last volume.
    pub vol: Option<usize>,
    /// Display window instead of the automatic range.
    pub window: Option<(f32, f32)>,
}

pub struct App {
    /// File name as given on the command line (shown while loading).
    pub file: String,
    pub vol: Option<Box<Volume>>,
    pub loading: Option<Loading>,
    pub error: Option<String>,
    /// Shared cursor in canonical (RAS+) voxel coordinates; every pane shows the slice through it.
    pub cursor: [usize; 3],
    /// Volume index along the 4th axis.
    pub t: usize,
    pub active: Plane,
    /// Visibility per plane (indexed by `Plane::index`).
    pub visible: [bool; 3],
    /// Zoom view (big view + overview) on this plane, if open.
    pub zoom: Option<Plane>,
    /// Zoom and pan per plane (remembered while switching planes).
    pub zooms: [Zoom; 3],
    /// The lightbox, if open (never with the zoom view).
    pub lightbox: Option<Lightbox>,
    /// The views Esc / Backspace go back to, the last one first (`App::go`, `App::go_back`).
    pub back: Vec<View>,
    /// The lightbox as it was last closed: it opens again that way (its tile size kept).
    pub lb_last: Lightbox,
    /// Which slices hold data (`lightbox::extent`), of which image (path) and volume: the lightbox spreads its tiles
    /// over them.
    pub lb_extent: RefCell<Option<(PathBuf, usize, Option<crate::render::lightbox::Extent>)>>,
    pub crosshair: bool,
    /// Plane colours (`P`, on by default): each crosshair line, and each pane's number, in the colour of its plane
    /// (`cmap::PLANE_RGB`), so that a line in one pane is seen to be the slice another pane shows. Off: both lines in
    /// the colour map's crosshair colour.
    pub plane_colors: bool,
    pub radiological: bool,
    pub window: Window,
    pub cmap: Colormap,
    pub mode: ColorMode,
    pub cell_aspect: f64,
    pub show_help: bool,
    /// The About box (Help → About), until a key or click closes it.
    pub show_about: bool,
    pub quit: bool,
    /// Terminal graphics, when the terminal supports a protocol (see `render::gfx::detect`).
    pub gfx: Option<Gfx>,
    /// Draw with `gfx` (true) or half blocks (false); `g` toggles.
    pub use_gfx: bool,
    /// Why graphics are unavailable, if detection had something to say.
    pub gfx_note: Option<String>,
    /// Interpolate (bilinear) when enlarging. Off by default: voxels are shown as they are, crisp squares, which is
    /// what QC needs; `s` toggles, `--smooth` starts with it on.
    pub smooth: bool,
    /// Ask the main loop for a full terminal redraw (images must be re-sent after overlays or mode switches).
    pub clear: bool,
    /// Metadata panel (header or sidecar), if open.
    pub meta: Option<Meta>,
    /// Keys go to the metadata panel (scrolling) rather than the panes.
    pub meta_focus: bool,
    /// With the layers panel focused: keys go to the window box under it rather than the list.
    pub win_focus: bool,
    pub win_edit: WinEdit,
    /// The window box's histogram: of which image (path) and volume, and the histogram (None: all zero).
    pub win_hist: RefCell<Option<(PathBuf, usize, Option<crate::vol::Histogram>)>>,
    /// Scroll offset per panel tab (lines); clamped when drawn.
    pub meta_scroll: [usize; 3],
    /// Screen regions from the last frame (set while drawing).
    pub hits: RefCell<Hits>,
    /// Applied by `set_volume`.
    pub start: Startup,
    /// Files given on the command line (`n` / `p` switch between them) and the one shown.
    pub files: Vec<PathBuf>,
    pub file_idx: usize,
    /// File to load next. The main loop starts it with `begin_load` once no other load is running.
    pub want: Option<usize>,
    /// Id of the most recent load; results of older loads are dropped.
    load_id: u64,
    /// World position (mm) and volume of the previous file, kept when switching files.
    carry: Option<([f64; 3], usize)>,
    /// The file picker, if open.
    pub picker: Option<Picker>,
    /// The go-to prompt, if open.
    pub goto: Option<Goto>,
    /// Jump mode, if on.
    pub jump: Option<Jump>,
    /// How long jump mode waits for the next label after a pick.
    pub jump_timeout: std::time::Duration,
    /// A path, directory or glob typed in the picker, for the main loop to expand (`files::expand`), which then
    /// calls `on_expanded`.
    pub expand: Option<String>,
    /// A directory for the main loop to list (`load::start_listing`), and the listing's id; the result comes back
    /// as `Msg::Listed`.
    pub want_listing: Option<(PathBuf, u64)>,
    next_list_id: u64,
    /// The last directory browsed for a file or layer, where the browser opens next time.
    pub browse_dir: Option<PathBuf>,
    /// Time-series plot under the image for 4D files (`t` toggles).
    pub show_ts: bool,
    /// The layer strip beside the panes: each image of the stack on its own, where there is room. Off until asked
    /// for (`u` toggles, `--strip` starts with it).
    pub show_strip: bool,
    drag: Option<Drag>,
    /// Where the mouse pointer is (for hover highlights), when the terminal reports motion.
    pub hover: Option<(u16, u16)>,
    /// The last left click (time, column, row), to spot double-clicks.
    pub last_click: Option<(web_time::Instant, u16, u16)>,
    /// Layers over the base image, bottom first. They stay when another file is shown.
    pub layers: Layers,
    /// Selected layer: 0 is the base image, i is `layers[i - 1]`. The display keys (w b c r, right-drag) act on it.
    pub sel: usize,
    /// Layers waiting for the main loop to start loading them (`begin_layer_loads`), and those loading.
    pub want_layers: Vec<(LayerSpec, bool)>,
    pub layer_loads: Vec<LayerLoad>,
    next_layer_id: u64,
    /// The last layer that could not be loaded (header and layers panel).
    pub layer_error: Option<String>,
    /// Where `S` saves snapshots (the working directory).
    pub snap_dir: PathBuf,
    /// The host can ask the user for files from their computer (the browser, where voxbox only sees files it is
    /// given): the picker's browser then starts with rows for that, and the welcome screen says files can be dropped.
    pub device_files: bool,
    /// The host's file chooser, asked for by the picker; the files come back through `App::on_device_files`.
    pub want_device: Option<Device>,
    /// A file the picker chose that the host must read first (the browser's remote files are held by name until
    /// read, `vfs::is_lazy`; one in a folder not listed yet isn't held at all). The host lists its folder if need
    /// be, reads it, and answers through `App::on_read`.
    pub want_read: Option<PathBuf>,
    /// FreeSurfer's colour table, for FreeSurfer label maps given no `lut=` (`LayerSpec::table`): from
    /// `$FREESURFER_HOME` in the terminal, from the server (`voxbox-server --freesurfer-home`) in the browser.
    pub freesurfer_lut: Option<PathBuf>,
    /// A short message in the footer (a saved snapshot), until it expires.
    pub flash: Option<Flash>,
    /// The menubar row above the header (`--no-menu` turns it off; F10 still opens the menus, over the header).
    pub show_menu: bool,
    /// The open menu, if any.
    pub menu: Option<MenuOpen>,
    /// Playing through the volumes (Space), if on.
    pub play: Option<Play>,
    /// Playback rate, volumes per second: negative plays backward (`<` / `>`, `--fps`).
    pub fps: f64,
    /// Where links to this view go (`Y`, `crate::link`); None: links can't be made here.
    pub share: Option<crate::link::Share>,
    /// Text to put on the clipboard (a link), for the host to take while the key that asked is being handled.
    pub want_clipboard: Option<String>,
}

/// A message shown in the footer for a few seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Flash {
    pub text: String,
    pub error: bool,
    pub until: web_time::Instant,
}

/// How long a footer message stays.
pub const FLASH_TIME: std::time::Duration = std::time::Duration::from_secs(4);

impl App {
    pub fn new(file: String, mode: ColorMode, cell_aspect: f64) -> Self {
        App {
            file,
            vol: None,
            loading: None,
            error: None,
            cursor: [0; 3],
            t: 0,
            active: Plane::Axial,
            visible: [true; 3],
            zoom: None,
            zooms: [Zoom::default(); 3],
            lightbox: None,
            back: Vec::new(),
            lb_last: Lightbox::default(),
            lb_extent: RefCell::new(None),
            crosshair: true,
            plane_colors: true,
            radiological: false,
            window: Window { lo: 0.0, hi: 1.0 },
            cmap: Colormap::Gray,
            mode,
            cell_aspect,
            show_help: false,
            show_about: false,
            quit: false,
            gfx: None,
            use_gfx: false,
            gfx_note: None,
            smooth: false,
            clear: false,
            meta: None,
            meta_focus: false,
            win_focus: false,
            win_edit: WinEdit::default(),
            win_hist: RefCell::new(None),
            meta_scroll: [0; 3],
            hits: RefCell::new(Hits::default()),
            start: Startup::default(),
            files: Vec::new(),
            file_idx: 0,
            want: None,
            load_id: 0,
            carry: None,
            picker: None,
            goto: None,
            jump: None,
            jump_timeout: JUMP_TIMEOUT,
            expand: None,
            want_listing: None,
            next_list_id: 0,
            browse_dir: None,
            show_ts: true,
            show_strip: false,
            drag: None,
            hover: None,
            last_click: None,
            layers: Layers::default(),
            sel: 0,
            want_layers: Vec::new(),
            layer_loads: Vec::new(),
            next_layer_id: 0,
            layer_error: None,
            snap_dir: PathBuf::from("."),
            device_files: false,
            want_device: None,
            want_read: None,
            freesurfer_lut: crate::render::layer::freesurfer_table(),
            flash: None,
            show_menu: false,
            menu: None,
            play: None,
            fps: PLAY_FPS,
            share: None,
            want_clipboard: None,
        }
    }

    /// Show a loaded volume: cursor at the centre, first volume, automatic window, unless `start` says otherwise.
    /// After a switch from another file, the cursor keeps its world position and the volume index is kept.
    pub fn set_volume(&mut self, v: Box<Volume>) {
        let st = self.start;
        let (at, vol) = match self.carry {
            Some((mm, t)) => (Some(At::Mm(mm)), Some(t)),
            None => (st.at, st.vol),
        };
        self.cursor = match at {
            Some(At::Vox(ijk)) => Some(v.canon.from_voxel(ijk)),
            Some(At::Mm(mm)) => v.canon.from_world(mm).map(|c| v.canon.nearest(c)),
            None => None,
        }
        .unwrap_or_else(|| v.canon.dims.map(|d| d / 2));
        self.t = vol.unwrap_or(0).min(v.nt.saturating_sub(1));
        self.window = match st.window {
            Some((lo, hi)) => Window { lo, hi },
            None => Window { lo: v.range.0, hi: v.range.1 },
        };
        self.vol = Some(v);
        self.loading = None;
        self.error = None;
        self.jump = None;
    }

    /// A load finished. Results of superseded loads, or of a load the user has already moved past (another file is
    /// waiting in `want`), are dropped.
    pub fn on_msg(&mut self, m: Msg) {
        // layers first: their ids are separate, and they must not touch the base file's load state
        let id = match m {
            Msg::LayerLoaded(id, v) => return self.on_layer(id, Ok(v)),
            Msg::LayerFailed(id, e) => return self.on_layer(id, Err(e)),
            // listings neither: they belong to the picker
            Msg::Listed(id, dir, r) => return self.on_listed(id, dir, r),
            Msg::Loaded(id, _) | Msg::Failed(id, _) => id,
        };
        if id != self.load_id {
            return;
        }
        self.loading = None;
        if self.want.is_some() {
            return;
        }
        match m {
            Msg::Loaded(_, v) => self.set_volume(v),
            Msg::Failed(_, e) => self.error = Some(e),
            Msg::LayerLoaded(..) | Msg::LayerFailed(..) | Msg::Listed(..) => {}
        }
    }

    /// Queue a layer; the main loop starts loading it (`begin_layer_loads`). `select`: select it once loaded.
    pub fn add_layer(&mut self, spec: LayerSpec, select: bool) {
        self.want_layers.push((spec, select));
    }

    /// Hand out ids for the queued layers; the caller starts each load and passes its progress to
    /// `layer_started`.
    pub fn begin_layer_loads(&mut self) -> Vec<(PathBuf, u64)> {
        std::mem::take(&mut self.want_layers)
            .into_iter()
            .map(|(spec, select)| {
                self.next_layer_id += 1;
                let id = self.next_layer_id;
                let path = spec.path.clone();
                self.layer_loads.push(LayerLoad { id, spec, select, loading: None });
                (path, id)
            })
            .collect()
    }

    /// Load the queued layers here and now, without background threads (`--snapshot` has no event loop). Stops at
    /// the first that can't be loaded.
    pub fn load_layers_now(&mut self) -> Result<(), String> {
        for (path, id) in self.begin_layer_loads() {
            let r = Volume::open(&path, &std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0))).map(Box::new);
            self.on_layer(id, r);
            if let Some(e) = self.layer_error.take() {
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn layer_started(&mut self, id: u64, l: Loading) {
        if let Some(ll) = self.layer_loads.iter_mut().find(|ll| ll.id == id) {
            ll.loading = Some(l);
        }
    }

    fn on_layer(&mut self, id: u64, r: Result<Box<Volume>, String>) {
        let Some(i) = self.layer_loads.iter().position(|ll| ll.id == id) else { return };
        let ll = self.layer_loads.remove(i);
        match r.and_then(|v| ll.spec.build(v, self.freesurfer_lut.as_deref())) {
            Ok(layer) => {
                self.layers.push(layer);
                // the layer strip gains a group (or appears): the panes move, images must be sent again
                if self.show_strip {
                    self.clear = self.graphics().is_some();
                }
                if ll.select {
                    self.sel = self.layers.len();
                }
                self.layer_error = None;
            }
            Err(e) => self.layer_error = Some(e),
        }
    }

    /// The selected layer (None: the base image is selected).
    pub fn selected(&self) -> Option<&Layer> {
        self.sel.checked_sub(1).and_then(|i| self.layers.get(i))
    }

    /// The window the display keys change: the base's, or the selected scalar layer's (None for labels).
    pub fn sel_window(&self) -> Option<Window> {
        match self.selected() {
            None => Some(self.window),
            Some(Layer { style: Style::Scalar { window, .. }, .. }) => Some(*window),
            Some(_) => None,
        }
    }

    /// The colour map the display keys change (None for labels).
    pub fn sel_cmap(&self) -> Option<Colormap> {
        match self.selected() {
            None => Some(self.cmap),
            Some(Layer { style: Style::Scalar { cmap, .. }, .. }) => Some(*cmap),
            Some(_) => None,
        }
    }

    fn put_window(&mut self, w: Window) {
        match self.sel {
            0 => self.window = w,
            i => {
                if let Some(Layer { style: Style::Scalar { window, .. }, .. }) = self.layers.get_mut(i - 1) {
                    *window = w;
                }
            }
        }
    }

    fn cycle_cmap(&mut self, back: bool) {
        let step = |c: Colormap| if back { c.prev() } else { c.next() };
        match self.sel {
            0 => self.cmap = step(self.cmap),
            i => {
                if let Some(Layer { style: Style::Scalar { cmap, .. }, .. }) = self.layers.get_mut(i - 1) {
                    *cmap = step(*cmap);
                }
            }
        }
    }

    /// The selected layer's image (the base's when it is selected).
    fn sel_volume(&self) -> Option<&Volume> {
        match self.selected() {
            Some(l) => Some(&l.vol),
            None => self.vol.as_deref(),
        }
    }

    /// Show or hide one overlay (`i` into `layers`), or all of them (`None`: hide all if any is shown).
    fn toggle_visible(&mut self, i: Option<usize>) {
        match i {
            Some(i) => {
                if let Some(l) = self.layers.get_mut(i) {
                    l.visible = !l.visible;
                }
            }
            None => {
                let show = !self.layers.list().iter().any(|l| l.visible);
                self.layers.iter_mut().for_each(|l| l.visible = show);
            }
        }
    }

    /// Keys for the focused layers panel; false for keys it doesn't take.
    fn layers_key(&mut self, k: KeyEvent) -> bool {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let overlay = self.sel.checked_sub(1).filter(|&i| i < self.layers.len());
        let row = self.layers.row_of(self.sel);
        let last = self.layers.rows() - 1;
        match k.code {
            // rows are listed bottom of the stack first: ⇧↑ moves the selection down the stack, ⇧↓ up
            KeyCode::Up if shift => self.sel = self.layers.shift(self.sel, true),
            KeyCode::Down if shift => self.sel = self.layers.shift(self.sel, false),
            KeyCode::Up => self.sel = self.layers.sel_at(row.saturating_sub(1)),
            KeyCode::Down => self.sel = self.layers.sel_at((row + 1).min(last)),
            KeyCode::Home => self.sel = self.layers.sel_at(0),
            KeyCode::End => self.sel = self.layers.sel_at(last),
            KeyCode::Char(' ') => self.toggle_selected(),
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Char('-') => {
                let d = if k.code == KeyCode::Char('-') { -0.1 } else { 0.1 };
                let step = |o: f32| (((o + d) * 10.0).round() / 10.0).clamp(0.0, 1.0);
                match overlay {
                    Some(i) => {
                        if let Some(l) = self.layers.get_mut(i) {
                            l.style.set_opacity(step(l.style.opacity()));
                        }
                    }
                    None => {
                        let b = self.layers.base_mut();
                        b.opacity = step(b.opacity);
                    }
                }
            }
            KeyCode::Char('e') => {
                if let Some(Layer { style: Style::Labels { outline, .. }, .. }) =
                    overlay.and_then(|i| self.layers.get_mut(i))
                {
                    *outline = !*outline;
                }
            }
            KeyCode::Char('a') if self.vol.is_some() => self.open_picker(Purpose::AddLayer),
            // only for a 4D layer: otherwise f is the zoom view's "centre on the cursor"
            KeyCode::Char('f') if self.sel_4d_layer().is_some() => {
                if let Some(i) = overlay {
                    self.toggle_follow(i);
                }
            }
            KeyCode::Char('m') if overlay.is_some_and(|i| self.can_promote(i)) => {
                if let Some(i) = overlay {
                    self.promote(i);
                }
            }
            KeyCode::Char('T') => {
                if let Some(i) = overlay.filter(|&i| self.layers.get(i).is_some_and(|l| l.style.is_labels())) {
                    self.open_picker(Purpose::Lut(i));
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                // the base can't be removed (it is the image being viewed)
                if let Some(i) = overlay {
                    self.layers.remove(i);
                    self.sel = self.layers.sel_at(row.min(self.layers.rows() - 1));
                    if self.show_strip {
                        self.clear = self.graphics().is_some();
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Show or hide the selected image: a layer, or the base itself (the panes keep its grid, drawn black).
    fn toggle_selected(&mut self) {
        match self.sel.checked_sub(1) {
            Some(i) => self.toggle_visible(Some(i)),
            None => {
                let b = self.layers.base_mut();
                b.visible = !b.visible;
            }
        }
    }

    /// Set the files to show and ask for the first one.
    pub fn set_files(&mut self, files: Vec<PathBuf>) {
        self.file_idx = 0;
        self.file = files.first().map(|f| f.display().to_string()).unwrap_or_default();
        self.want = (!files.is_empty()).then_some(0);
        self.files = files;
    }

    /// `n` / `p`: ask for the file `d` places on from the current (or already requested) one; no wrap-around.
    fn step_file(&mut self, d: isize) {
        if self.files.len() < 2 {
            return;
        }
        self.play = None;
        let from = self.want.unwrap_or(self.file_idx);
        let to = (from as isize + d).clamp(0, self.files.len() as isize - 1) as usize;
        if to != from {
            // back to the file being shown (or still loading): nothing to do
            self.want = (to != self.file_idx).then_some(to);
        }
    }

    /// Indices of the files that match the picker's query: every word, ignoring case, appears in the path.
    pub fn picker_matches(&self) -> Vec<usize> {
        let q = self.picker.as_ref().map(|p| p.query.as_str()).unwrap_or_default();
        let files = self.picker_files();
        (0..files.len()).filter(|&i| words_match(q, &files[i].to_string_lossy())).collect()
    }

    /// The files the picker lists: its own (adding a layer from a typed glob) or the session's.
    pub fn picker_files(&self) -> &[PathBuf] {
        self.picker.as_ref().and_then(|p| p.list.as_deref()).unwrap_or(&self.files)
    }

    /// The browser's rows: the computer's files and folders (the browser, while nothing is typed), `..` (while nothing
    /// is typed), then the directories and the files the picker is for
    /// (images, or colour tables for `T`) whose name has every word of the query. Hidden entries are listed once
    /// the query starts with `.`; a query that is a path filters out everything (Enter goes there).
    pub fn browse_rows(&self) -> Vec<Row> {
        let Some(p) = &self.picker else { return Vec::new() };
        let Some(entries) = &p.browse.entries else { return Vec::new() };
        let q = p.query.trim();
        if looks_like_path(q) {
            return Vec::new();
        }
        let mut rows = Vec::new();
        // the user's own computer first (the browser), wherever the browser is
        if q.is_empty() && self.device_files {
            rows.push(Row::Device(Device::Files));
            if !matches!(p.purpose, Purpose::Lut(_)) {
                rows.push(Row::Device(Device::Folder));
            }
        }
        if q.is_empty() && p.browse.dir.parent().is_some() {
            rows.push(Row::Parent);
        }
        let hidden = q.starts_with('.');
        for (i, e) in entries.iter().enumerate() {
            let wanted = e.is_dir || wanted_file(p.purpose, &e.path);
            if wanted && (hidden || !e.hidden()) && words_match(q, &e.name) {
                rows.push(Row::Entry(i));
            }
        }
        rows
    }

    /// Rows in the picker's current tab.
    fn picker_rows(&self) -> usize {
        match self.picker.as_ref().map(|p| p.tab) {
            Some(Tab::Browse) => self.browse_rows().len(),
            Some(Tab::Files) => self.picker_matches().len(),
            None => 0,
        }
    }

    /// Whether the picker has a list of files besides the browser (`Tab` switches): the session's files when
    /// opening, those or a glob's when adding a layer; never for a colour table.
    pub fn has_files_tab(&self) -> bool {
        match self.picker.as_ref() {
            Some(p) => match p.purpose {
                Purpose::Open => !self.files.is_empty(),
                Purpose::AddLayer => p.list.is_some() || !self.files.is_empty(),
                Purpose::Lut(_) => false,
            },
            None => false,
        }
    }

    /// Open the picker: on the session's files when there are several to choose from (`o`), otherwise on the
    /// directory browser.
    pub fn open_picker(&mut self, purpose: Purpose) {
        let files_tab = purpose == Purpose::Open && self.files.len() > 1;
        let sel = if files_tab { self.file_idx } else { 0 };
        self.picker = Some(Picker { sel, purpose, ..Picker::default() });
        if !files_tab {
            self.browse_start();
        }
    }

    /// Show the browser where it starts: the colour table's (or the labels image's) directory for `T`; the current
    /// file's for a layer; otherwise the last directory browsed, else the current file's (with that file selected),
    /// else the working directory.
    fn browse_start(&mut self) {
        let Some(p) = &self.picker else { return };
        let current = self.files.get(self.file_idx).map(|f| absolute(f));
        let (dir, reselect) = match p.purpose {
            Purpose::Lut(i) => {
                let near = self.layers.get(i).map(|l| match &l.style {
                    Style::Labels { lut: crate::render::layer::Lut { source: Some(s), .. }, .. } => absolute(s),
                    _ => absolute(&l.vol.path),
                });
                (near.as_deref().and_then(Path::parent).map(Path::to_path_buf), near)
            }
            // layers usually sit beside the base image
            Purpose::AddLayer if current.is_some() => {
                (current.as_deref().and_then(Path::parent).map(Path::to_path_buf), None)
            }
            _ => match &self.browse_dir {
                Some(d) => (Some(d.clone()), current.filter(|f| f.parent() == Some(d))),
                None => (current.as_deref().and_then(Path::parent).map(Path::to_path_buf), current),
            },
        };
        let dir = dir.unwrap_or_else(|| absolute(Path::new(".")));
        self.navigate(dir, reselect);
    }

    /// Show `dir` in the browser: its entries are asked for (`want_listing`), and `reselect` is selected once they
    /// arrive.
    fn navigate(&mut self, dir: PathBuf, reselect: Option<PathBuf>) {
        let Some(p) = self.picker.as_mut() else { return };
        self.next_list_id += 1;
        let id = self.next_list_id;
        p.tab = Tab::Browse;
        p.browse = Browser { dir: dir.clone(), entries: None, error: None, id, reselect };
        p.query.clear();
        p.sel = 0;
        p.note = None;
        self.want_listing = Some((dir, id));
    }

    /// A directory listing arrived; one for a directory the browser has since left is dropped.
    fn on_listed(&mut self, id: u64, _dir: PathBuf, r: Result<Vec<crate::files::Entry>, String>) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.browse.id != id {
            return;
        }
        match r {
            Ok(entries) => p.browse.entries = Some(entries),
            Err(e) => {
                p.browse.entries = Some(Vec::new());
                p.browse.error = Some(e);
            }
        }
        let target = p.browse.reselect.take();
        let rows = self.browse_rows();
        let Some(p) = self.picker.as_mut() else { return };
        let entries = p.browse.entries.as_deref().unwrap_or_default();
        let found = target.and_then(|t| rows.iter().position(|r| matches!(r, Row::Entry(i) if entries[*i].path == t)));
        // the directory we came from; else the first entry rather than `..` (or the rows for the computer's files),
        // so `→ → →` goes down (unless a key has already moved the selection)
        match found {
            Some(r) => p.sel = r,
            None if p.sel == 0 => p.sel = rows.iter().position(|r| matches!(r, Row::Entry(_))).unwrap_or(0),
            None => {}
        }
    }

    /// The browser goes up a directory, selecting the one it came from.
    fn browse_up(&mut self) {
        let Some(p) = &self.picker else { return };
        let dir = p.browse.dir.clone();
        if let Some(parent) = dir.parent() {
            self.navigate(parent.to_path_buf(), Some(dir));
        }
    }

    /// The selected browser row (`→` / Enter): a directory (or `..`) is entered, a file chosen.
    fn browse_activate(&mut self) {
        let rows = self.browse_rows();
        let Some(p) = &self.picker else { return };
        let entry = match rows.get(p.sel) {
            Some(Row::Parent) => return self.browse_up(),
            Some(Row::Entry(i)) => p.browse.entries.as_ref().map(|e| e[*i].clone()),
            Some(Row::Device(d)) => {
                self.want_device = Some(*d);
                return;
            }
            None => None,
        };
        match entry {
            Some(e) if e.is_dir => self.navigate(e.path, None),
            Some(e) => self.choose(e.path),
            _ => {}
        }
    }

    /// `Tab`: switch between the files and the browser (opened where it starts the first time).
    fn switch_tab(&mut self) {
        if !self.has_files_tab() {
            return;
        }
        let file_idx = self.file_idx;
        let Some(p) = self.picker.as_mut() else { return };
        p.query.clear();
        p.note = None;
        match p.tab {
            Tab::Browse => {
                p.tab = Tab::Files;
                p.sel = if p.purpose == Purpose::Open { file_idx } else { 0 };
            }
            // never browsed yet (listing ids start at 1)
            Tab::Files if p.browse.id == 0 => self.browse_start(),
            Tab::Files => {
                p.tab = Tab::Browse;
                p.sel = 0;
            }
        }
    }

    /// The number of volumes a typed T indexes: the selected layer's when it is 4D, else the base's (as ←→ step).
    pub fn goto_nt(&self) -> usize {
        match self.sel_4d_layer().and_then(|i| self.layers.get(i)) {
            Some(l) => l.vol.nt,
            None => self.vol.as_ref().map_or(1, |v| v.nt),
        }
    }

    fn goto_key(&mut self, k: KeyEvent) {
        let Some(g) = self.goto.as_mut() else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.goto = None,
            KeyCode::Enter => self.goto_submit(),
            KeyCode::Char('u') if ctrl => {
                g.query.clear();
                g.note = None;
            }
            KeyCode::Backspace => {
                g.query.pop();
                g.note = None;
            }
            KeyCode::Char(c) if !ctrl => {
                g.query.push(c);
                g.note = None;
            }
            _ => {}
        }
    }

    /// Enter in the go-to prompt: move the cursor (and the volume, if a T was typed), or say what is wrong and
    /// leave everything where it was. An empty prompt just closes.
    fn goto_submit(&mut self) {
        let Some(g) = self.goto.as_mut() else { return };
        if g.query.trim().is_empty() {
            self.goto = None;
            return;
        }
        let (ijk, t) = match parse_goto(&g.query) {
            Ok(x) => x,
            Err(e) => {
                g.note = Some(e);
                return;
            }
        };
        let nt = self.goto_nt();
        if t.is_some() && nt < 2 {
            if let Some(g) = self.goto.as_mut() {
                g.note = Some("this image has one volume: give i j k only".into());
            }
            return;
        }
        let Some(v) = &self.vol else { return };
        self.cursor = v.canon.from_voxel(ijk);
        if let Some(t) = t.map(|t| t.min(nt - 1)) {
            self.play = None;
            self.pick_volume(t);
        }
        if let Some(p) = self.zoom {
            self.center_on_cursor(p);
        }
        self.goto = None;
    }

    /// `'`: jump mode on the active view (the zoomed one in the zoom view), its grid over the part of the slice in
    /// view. That part comes from the zoom as it is now, not as it was last drawn: a zoom or pan key handled in the
    /// same batch as `'` has not been drawn yet.
    fn start_jump(&mut self) {
        let Some(v) = &self.vol else { return };
        let p = self.zoom.unwrap_or(self.active);
        let (ax, ay) = p.axes();
        let (w, h) = (v.canon.dims[ax], v.canon.dims[ay]);
        let whole = Region { x0: 0.0, x1: w as f64, y0: 0.0, y1: h as f64 };
        let region = match self.zoom {
            Some(_) => {
                let z = self.zooms[p.index()].factor;
                self.main_view(p).map_or(whole, |m| m.frame.region(z, self.zoom_center(p)))
            }
            None => whole,
        };
        self.meta_focus = false;
        self.jump = Some(Jump {
            plane: p,
            grid: JumpGrid::new(region, w, h),
            history: Vec::new(),
            origin: self.cursor,
            deadline: None,
        });
    }

    /// A key in jump mode: a label picks its intersection, Backspace takes the last pick back, Enter (or `'` again)
    /// keeps the cursor where it is, Esc puts it back where it was. Other keys do nothing, and neither do labels
    /// with Ctrl or Alt held.
    fn jump_key(&mut self, k: KeyEvent, now: web_time::Instant) {
        let Some(j) = self.jump.as_mut() else { return };
        let Some(v) = &self.vol else {
            self.end_jump();
            return;
        };
        let end = match k.code {
            KeyCode::Esc => {
                self.cursor = j.origin;
                true
            }
            KeyCode::Enter | KeyCode::Char('\'') => true,
            KeyCode::Backspace => {
                if let Some((g, c)) = j.history.pop() {
                    j.grid = g;
                    self.cursor = c;
                    j.deadline = (!j.history.is_empty()).then(|| now + self.jump_timeout);
                }
                false
            }
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                let Some((pt, next)) = j.grid.pick(c) else { return };
                let (x, y) = j.grid.voxel(pt);
                j.history.push((j.grid, self.cursor));
                j.grid = next;
                j.deadline = Some(now + self.jump_timeout);
                self.cursor = j.plane.from_xy(v.canon.dims, self.cursor, x, y, self.radiological);
                next.done()
            }
            _ => false,
        };
        if end {
            self.end_jump();
        }
    }

    /// End jump mode, leaving the cursor where it is. Images the magnifier covered are sent again: sixel and iTerm2
    /// images don't always repaint cleanly where another image was.
    fn end_jump(&mut self) {
        if self.jump.take().is_some() && self.hits.borrow().jump_mag.is_some() {
            self.clear |= self.graphics().is_some();
        }
    }

    /// End jump mode if its time is up (the cursor stays where the last pick put it).
    pub fn tick(&mut self, now: web_time::Instant) {
        if self.jump.as_ref().is_some_and(|j| j.deadline.is_some_and(|d| now >= d)) {
            self.end_jump();
        }
        if self.flash.as_ref().is_some_and(|f| now >= f.until) {
            self.flash = None;
        }
        if self.play.is_some() && !self.can_play() {
            self.play = None;
        }
        if let Some(p) = self.play
            && now >= p.next
        {
            self.advance_volume(if self.fps < 0.0 { -1 } else { 1 });
            // one volume per tick however late it is: a slow frame doesn't bring a burst of catch-up steps
            let next = (p.next + self.play_interval()).max(now);
            self.play = Some(Play { next });
        }
    }

    /// How long until playback shows the next volume, if it is playing.
    pub fn play_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.play.map(|p| p.next.saturating_duration_since(now))
    }

    /// The time between volumes when playing.
    pub fn play_interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(1.0 / self.fps.abs().clamp(PLAY_FPS_RANGE.0, PLAY_FPS_RANGE.1))
    }

    /// Whether there is something to play through: the selected 4D layer, or a 4D base (what ←→ step).
    pub fn can_play(&self) -> bool {
        self.vol.as_ref().is_some_and(|v| v.nt > 1) || self.sel_4d_layer().is_some()
    }

    /// Space: start playing through the volumes (the first step after one interval, so the volume shown now is
    /// shown for as long as the others), or stop.
    pub fn toggle_play(&mut self) {
        self.play = match self.play {
            Some(_) => None,
            None if self.can_play() => Some(Play { next: web_time::Instant::now() + self.play_interval() }),
            None => None,
        };
    }

    /// `>` / `<`: the next rate of the signed ladder of [`PLAY_RATES`] toward forward (`d > 0`) or backward, clamped
    /// to the ends. Forward playback slows down, then turns round past the slowest rate and speeds up backward; and
    /// back again the other way.
    fn play_speed(&mut self, d: i32) {
        let f = self.fps;
        let to = if d > 0 {
            play_ladder().find(|&r| r > f + 1e-9).unwrap_or(f.max(play_max()))
        } else {
            play_ladder().rev().find(|&r| r < f - 1e-9).unwrap_or(f.min(-play_max()))
        };
        self.fps = to;
        if self.play.is_some() {
            self.play = Some(Play { next: web_time::Instant::now() + self.play_interval() });
        }
    }

    /// Playback's step, `d` (±1) volumes on in what ←→ step (the selected 4D layer, else the base), wrapping round
    /// from the last volume to the first (or, backward, from the first to the last).
    fn advance_volume(&mut self, d: isize) {
        let wrap = |t: usize, nt: usize| (t as isize + d).rem_euclid(nt as isize) as usize;
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.t;
        if let Some(i) = self.sel_4d_layer()
            && let Some(l) = self.layers.get_mut(i)
        {
            let shown = l.volume_index(t, base_nt);
            l.t = LayerT::Fixed(wrap(shown, l.vol.nt));
            return;
        }
        if base_nt > 1 {
            self.t = wrap(self.t, base_nt);
        }
    }

    /// Show `text` in the footer for a moment (in the error colour when `error`).
    pub fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.flash = Some(Flash { text: text.into(), error, until: web_time::Instant::now() + FLASH_TIME });
    }

    /// How long until the footer message goes, if one is showing.
    pub fn flash_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.flash.as_ref().map(|f| f.until.saturating_duration_since(now))
    }

    /// `S`: save what the active pane (the zoomed view, when open) shows as a PNG in `snap_dir`, at a resolution of its
    /// own (`snapshot::pane_image`), crosshair included. The footer says where it went (or why it couldn't).
    pub fn save_snapshot(&mut self) {
        if self.lightbox.is_some() {
            self.save_lightbox();
            return;
        }
        let Some(vol) = self.vol.as_deref() else { return };
        let plane = self.zoom.unwrap_or(self.active);
        let shown = self.hits.borrow().shown.iter().find(|(p, ..)| *p == plane).map(|&(_, f, r)| (f, r));
        let t = (vol.nt > 1).then_some(self.t);
        let n = self.cursor[plane.normal()] + 1;
        let name = snapshot::default_name(&snapshot::stem(vol), plane, n, t, self.zoom.is_some());
        let r = shown
            .ok_or_else(|| format!("the {} pane is not on screen", plane.title()))
            .and_then(|(frame, region)| snapshot::pane_image(self, plane, frame, region))
            .and_then(|img| {
                let path = snapshot::free_path(&self.snap_dir, &name);
                snapshot::save(&img, &path).map(|()| path)
            });
        let (text, error) = match r {
            Ok(p) => (format!("saved {}", p.display()), false),
            Err(e) => (format!("snapshot failed: {e}"), true),
        };
        tracing::info!("{text}");
        self.notify(text, error);
    }

    /// `S` in the lightbox: the slices it shows, in its columns, as one PNG in `snap_dir` (`snapshot::lightbox_image`),
    /// at least `VIEW_LONG` wide.
    fn save_lightbox(&mut self) {
        let Some(vol) = self.vol.as_deref() else { return };
        let plane = self.active;
        let (slices, cols) = {
            let h = self.hits.borrow();
            (h.tiles.iter().map(|t| t.0).collect::<Vec<_>>(), h.lb_cols as usize)
        };
        let t = (vol.nt > 1).then_some(self.t);
        let name = snapshot::lightbox_name(&snapshot::stem(vol), plane, t);
        let r = (!slices.is_empty())
            .then_some(())
            .ok_or_else(|| "the lightbox is not on screen".to_string())
            .and_then(|()| {
                let k = snapshot::lightbox_scale(vol, plane, cols);
                snapshot::lightbox_image(self, plane, &slices, cols, k, self.radiological)
            })
            .and_then(|img| {
                let path = snapshot::free_path(&self.snap_dir, &name);
                snapshot::save(&img, &path).map(|()| path)
            });
        let (text, error) = match r {
            Ok(p) => (format!("saved {}", p.display()), false),
            Err(e) => (format!("snapshot failed: {e}"), true),
        };
        tracing::info!("{text}");
        self.notify(text, error);
    }

    /// Which slices of the base image hold data (cached per image and volume), for the lightbox.
    pub fn lb_extent(&self, v: &Volume) -> Option<crate::render::lightbox::Extent> {
        let mut c = self.lb_extent.borrow_mut();
        match &*c {
            // while playing, the tiles stay on the slices they showed: motion between volumes doesn't shift them
            Some((p, t, e)) if *p == v.path && (*t == self.t || self.play.is_some()) => *e,
            _ => {
                let e = crate::render::lightbox::extent(v, self.t);
                *c = Some((v.path.clone(), self.t, e));
                e
            }
        }
    }

    /// What fills the screen now.
    pub fn view(&self) -> View {
        match (self.zoom, self.lightbox) {
            (Some(_), _) => View::Zoom,
            (None, Some(_)) => View::Lightbox,
            (None, None) => View::Panes,
        }
    }

    /// Show `to`: the zoom view on the active plane (the cursor's slice), the lightbox as it was last closed, or the
    /// panes. Images are sent again when the lightbox opens or closes.
    fn show(&mut self, to: View) {
        let had_lb = self.lightbox.is_some();
        if let Some(l) = self.lightbox.take() {
            self.lb_last = l;
        }
        self.zoom = None;
        match to {
            View::Panes => {}
            View::Zoom => self.zoom = Some(self.active),
            View::Lightbox => self.lightbox = Some(self.lb_last),
        }
        if had_lb != self.lightbox.is_some() {
            self.clear = self.graphics().is_some();
        }
    }

    /// Go on to `to`, remembering the view left so that Esc / Backspace come back to it. A view already on the way
    /// back is gone back to instead (`z` and `m` in turn don't pile up a trail to undo).
    fn go(&mut self, to: View) {
        let from = self.view();
        if from == to {
            return;
        }
        match self.back.iter().position(|&v| v == to) {
            Some(i) => self.back.truncate(i),
            None => self.back.push(from),
        }
        self.show(to);
    }

    /// Esc / Backspace: back to the view this one was opened from (the panes, if none).
    fn go_back(&mut self) {
        let to = self.back.pop().unwrap_or(View::Panes);
        self.show(to);
    }

    /// Where Esc / Backspace go from here, for the hints.
    pub fn back_label(&self) -> &'static str {
        match self.back.last() {
            Some(View::Zoom) => "zoom",
            Some(View::Lightbox) => "lightbox",
            Some(View::Panes) | None => "panes",
        }
    }

    /// Move the cursor `d` tiles on in the lightbox as last drawn (from between two tiles, the first step lands on
    /// the next one that way), clamped to the first and last.
    fn lb_step(&mut self, d: isize) {
        let n = self.active.normal();
        let tiles: Vec<usize> = self.hits.borrow().tiles.iter().map(|t| t.0).collect();
        if tiles.is_empty() || d == 0 {
            return;
        }
        let cur = self.cursor[n];
        let k = tiles.partition_point(|&s| s < cur) as isize;
        let on = tiles.get(k as usize) == Some(&cur);
        let to = if on || d < 0 { k.saturating_add(d) } else { k.saturating_add(d - 1) };
        self.cursor[n] = tiles[to.clamp(0, tiles.len() as isize - 1) as usize];
    }

    /// `+` / `-` in the lightbox: fewer, bigger tiles or more, smaller ones (one column at a time, from the count
    /// asked for last, so keys that come before the next frame all count).
    fn lb_cols(&mut self, d: i32) {
        let (drawn, most) = {
            let h = self.hits.borrow();
            (h.lb_cols.max(1), h.lb_max_cols.max(1))
        };
        if let Some(l) = self.lightbox.as_mut() {
            let now = l.cols.unwrap_or(drawn).min(most) as i32;
            l.cols = Some((now + d).clamp(1, most as i32) as u16);
        }
    }

    /// How long until jump mode ends by itself, if it will.
    pub fn jump_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.jump.as_ref()?.deadline.map(|d| d.saturating_duration_since(now))
    }

    fn close_picker(&mut self) {
        self.picker = None;
        // images under the dialog must be sent again
        self.clear = self.graphics().is_some();
    }

    fn picker_key(&mut self, k: KeyEvent) {
        let n = self.picker_rows();
        let Some(p) = self.picker.as_mut() else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let browse = p.tab == Tab::Browse;
        let step = |sel: usize, d: isize| (sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        match k.code {
            KeyCode::Esc => self.close_picker(),
            KeyCode::Enter => self.picker_submit(),
            KeyCode::Tab | KeyCode::BackTab => self.switch_tab(),
            KeyCode::Up => p.sel = step(p.sel, -1),
            KeyCode::Down => p.sel = step(p.sel, 1),
            KeyCode::PageUp => p.sel = step(p.sel, -10),
            KeyCode::PageDown => p.sel = step(p.sel, 10),
            KeyCode::Home => p.sel = 0,
            KeyCode::End => p.sel = n.saturating_sub(1),
            KeyCode::Left if browse => self.browse_up(),
            KeyCode::Right if browse => self.browse_activate(),
            KeyCode::Backspace if browse && p.query.is_empty() => self.browse_up(),
            KeyCode::Char('o') if ctrl => self.expand_here(),
            // Space marks while nothing is typed (then it separates filter words); Ctrl-Space always marks
            KeyCode::Char(' ') if !matches!(p.purpose, Purpose::Lut(_)) && (ctrl || p.query.is_empty()) => {
                self.toggle_mark()
            }
            KeyCode::Char('u') if ctrl => {
                p.query.clear();
                p.sel = 0;
            }
            KeyCode::Backspace => {
                p.query.pop();
                p.sel = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                p.query.push(c);
                p.sel = 0;
                p.note = None;
            }
            _ => {}
        }
    }

    /// The file of the selected row (absolute), if it is a file.
    fn sel_file(&self) -> Option<PathBuf> {
        let p = self.picker.as_ref()?;
        match p.tab {
            Tab::Browse => match self.browse_rows().get(p.sel)? {
                Row::Entry(i) => p.browse.entries.as_ref()?.get(*i).filter(|e| !e.is_dir).map(|e| e.path.clone()),
                Row::Parent | Row::Device(_) => None,
            },
            Tab::Files => self.picker_matches().get(p.sel).map(|&i| absolute(&self.picker_files()[i])),
        }
    }

    /// Space: mark the selected file, or unmark it, and move down a row (on a folder, only move down).
    fn toggle_mark(&mut self) {
        let n = self.picker_rows();
        let file = self.sel_file();
        let Some(p) = self.picker.as_mut() else { return };
        if matches!(p.purpose, Purpose::Lut(_)) {
            return;
        }
        if let Some(f) = file {
            match p.marked.iter().position(|m| *m == f) {
                Some(i) => {
                    p.marked.remove(i);
                }
                None => p.marked.push(f),
            }
        }
        p.sel = (p.sel + 1).min(n.saturating_sub(1));
    }

    /// `Ctrl-O` in the browser: every image under the selected directory (or the one shown), searched recursively,
    /// becomes the file list (adding a layer: the picker's own list).
    fn expand_here(&mut self) {
        let rows = self.browse_rows();
        let Some(p) = &self.picker else { return };
        if p.tab != Tab::Browse || matches!(p.purpose, Purpose::Lut(_)) {
            return;
        }
        let entries = p.browse.entries.as_deref().unwrap_or_default();
        let dir = match rows.get(p.sel) {
            Some(Row::Entry(i)) if entries[*i].is_dir => entries[*i].path.clone(),
            _ => p.browse.dir.clone(),
        };
        self.expand = Some(dir.to_string_lossy().into_owned());
    }

    /// Enter. Browser: enter the selected directory or choose the file; a typed path is gone to. Files: open the
    /// selected file; or, for a glob or a query no file matches, take the query as a path.
    fn picker_submit(&mut self) {
        let Some(p) = &self.picker else { return };
        let q = p.query.trim().to_string();
        if p.tab == Tab::Browse {
            if looks_like_path(&q) || (!q.is_empty() && self.browse_rows().is_empty()) {
                self.submit_path(&q);
            } else if !p.marked.is_empty() {
                self.choose_marked();
            } else {
                self.browse_activate();
            }
            return;
        }
        let matches = self.picker_matches();
        // adding a layer, a file named outright is taken as it is (opening, the highlighted file wins)
        let named = p.purpose == Purpose::AddLayer && crate::vfs::is_file(Path::new(&q));
        if !q.is_empty() && (crate::files::is_glob(&q) || matches.is_empty() || named) {
            self.submit_path(&q);
            return;
        }
        if !p.marked.is_empty() {
            return self.choose_marked();
        }
        self.files_activate();
    }

    /// The selected row of the files tab is chosen (whatever is typed).
    fn files_activate(&mut self) {
        let matches = self.picker_matches();
        let Some(p) = &self.picker else { return };
        let Some(&i) = matches.get(p.sel) else { return };
        match p.purpose {
            Purpose::Open => {
                self.want = (i != self.file_idx).then_some(i);
                self.close_picker();
            }
            _ => {
                let path = self.picker_files()[i].clone();
                self.choose(path);
            }
        }
    }

    /// A double-clicked picker row: a directory (or `..`) is entered, a file chosen.
    fn picker_activate(&mut self) {
        match self.picker.as_ref().map(|p| p.tab) {
            Some(Tab::Browse) => self.browse_activate(),
            Some(Tab::Files) => self.files_activate(),
            None => {}
        }
    }

    /// A left click in the picker: a folder of the title goes there (selecting the folder we came from), a row is
    /// selected, and chosen on a double-click. Clicks elsewhere do nothing.
    fn picker_click(&mut self, col: u16, row: u16, double: bool) {
        let pos = (col, row).into();
        let (crumb, hit) = {
            let h = self.hits.borrow();
            (
                h.picker_crumbs.iter().find(|c| c.1.contains(pos)).map(|c| c.0.clone()),
                h.picker_rows.iter().find(|r| r.1.contains(pos)).map(|r| r.0),
            )
        };
        if let Some(dir) = crumb {
            let from = self.picker.as_ref().map(|p| p.browse.dir.clone());
            let child = from.and_then(|f| f.ancestors().find(|a| a.parent() == Some(&dir)).map(Path::to_path_buf));
            self.navigate(dir, child);
            return;
        }
        let Some(i) = hit else { return };
        if let Some(p) = self.picker.as_mut() {
            p.sel = i;
        }
        // the rows for the computer's files are buttons: one click
        let button = self.picker.as_ref().is_some_and(|p| p.tab == Tab::Browse)
            && matches!(self.browse_rows().get(i), Some(Row::Device(_)));
        if double || button {
            self.picker_activate();
        }
    }

    /// A path typed in the picker (`~` allowed; relative to the directory browsed, or in the files tab to the
    /// working directory): a directory is browsed, a file chosen, a glob (or anything else) expanded.
    fn submit_path(&mut self, q: &str) {
        let Some(p) = self.picker.as_mut() else { return };
        let mut path = crate::files::tilde(q);
        if p.tab == Tab::Browse && path.is_relative() {
            path = normalize(&p.browse.dir.join(path));
        }
        if !crate::files::is_glob(q) && crate::vfs::is_dir(&path) {
            self.navigate(absolute(&path), None);
        } else if !crate::files::is_glob(q)
            && (crate::vfs::is_file(&path) || (matches!(p.purpose, Purpose::Lut(_)) && crate::vfs::is_remote(&path)))
        {
            // (a remote colour table in a folder not listed yet: the host lists it and reads the table, `want_read`)
            self.choose(path);
        } else if matches!(p.purpose, Purpose::Lut(_)) {
            let why = if crate::files::is_glob(q) { "a colour table is one file" } else { "no such file" };
            p.note = Some((format!("{q}: {why}"), true));
        } else {
            self.expand = Some(if p.tab == Tab::Browse { path.to_string_lossy().into_owned() } else { q.to_string() });
        }
    }

    /// The picker's choice: a file to show (appended to the session's files unless already there), a layer to add,
    /// or a colour table for a labels layer.
    fn choose(&mut self, path: PathBuf) {
        let Some(purpose) = self.picker.as_ref().map(|p| p.purpose) else { return };
        let abs = absolute(&path);
        match purpose {
            Purpose::Open => {
                let i = self.append_file(path);
                self.show_file(i);
            }
            Purpose::AddLayer => self.add_layer(LayerSpec::new(path, Kind::Auto), true),
            Purpose::Lut(i) => {
                // a remote table not here yet: read first, then used (`on_read`)
                if crate::vfs::is_lazy(&path) || (crate::vfs::is_remote(&path) && !crate::vfs::is_file(&path)) {
                    if let Some(p) = self.picker.as_mut() {
                        let name = path
                            .file_name()
                            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                        p.note = Some((format!("reading {name}…"), false));
                        p.reading = Some(path.clone());
                    }
                    self.want_read = Some(path);
                    return;
                }
                if !self.use_lut(i, &path) {
                    return;
                }
            }
        }
        if !matches!(purpose, Purpose::Lut(_)) {
            self.browse_dir = abs.parent().map(Path::to_path_buf);
        }
        self.close_picker();
    }

    /// Read the colour table at `path` into labels layer `i`; false (the picker says why) if it can't be read.
    fn use_lut(&mut self, i: usize, path: &Path) -> bool {
        match crate::render::layer::Lut::read(path) {
            Ok(table) => {
                if let Some(Layer { style: Style::Labels { lut, .. }, .. }) = self.layers.get_mut(i) {
                    *lut = table;
                }
                true
            }
            Err(e) => {
                if let Some(p) = self.picker.as_mut() {
                    p.note = Some((e, true));
                }
                false
            }
        }
    }

    /// The host has read the file the picker asked for (`want_read`), or couldn't: a colour table still waited for
    /// is used now (closing the picker), else the picker says why. One the picker no longer waits for is dropped.
    pub fn on_read(&mut self, path: &Path, result: Result<(), String>) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.reading.as_deref() != Some(path) {
            return;
        }
        p.reading = None;
        let Purpose::Lut(i) = p.purpose else { return };
        match result {
            Ok(()) => {
                if self.use_lut(i, path) {
                    self.close_picker();
                }
            }
            Err(e) => p.note = Some((format!("{}: {e}", path.display()), true)),
        }
    }

    /// `path`'s index in the session's files, appended to the end if it isn't there yet.
    fn append_file(&mut self, path: PathBuf) -> usize {
        let abs = absolute(&path);
        match self.files.iter().position(|f| absolute(f) == abs) {
            Some(i) => i,
            None => {
                self.files.push(path);
                self.files.len() - 1
            }
        }
    }

    /// Show session file `i` (nothing to do if it is the one shown, or loading).
    fn show_file(&mut self, i: usize) {
        let shown = self.vol.is_some() || self.loading.is_some();
        self.want = (i != self.file_idx || !shown).then_some(i);
    }

    /// Enter with files marked: opening, all are appended to the session's files (those not there yet) and the first
    /// is shown; adding layers, each becomes a layer, the last one selected.
    fn choose_marked(&mut self) {
        let Some(p) = self.picker.as_mut() else { return };
        let purpose = p.purpose;
        let marked = std::mem::take(&mut p.marked);
        let Some(first) = marked.first().cloned() else { return };
        match purpose {
            Purpose::Open => {
                let idx: Vec<usize> = marked.into_iter().map(|f| self.append_file(f)).collect();
                self.show_file(idx[0]);
            }
            Purpose::AddLayer => {
                let n = marked.len();
                for (k, f) in marked.into_iter().enumerate() {
                    self.add_layer(LayerSpec::new(f, Kind::Auto), k + 1 == n);
                }
            }
            Purpose::Lut(_) => return,
        }
        self.browse_dir = first.parent().map(Path::to_path_buf);
        self.close_picker();
    }

    /// Files the user handed over from their computer (the host's chooser, or dropped on the page), as the paths they
    /// now have (in memory, `crate::vfs`): files, or folders to search. They go where the open picker would put its
    /// choice: opened (appended to the session's files, the first one shown), added as layers, or used as the colour
    /// table. With no picker open, they are opened.
    pub fn on_device_files<S: AsRef<str>>(&mut self, roots: &[S]) {
        let purpose = self.picker.as_ref().map_or(Purpose::Open, |p| p.purpose);
        let refuse = |app: &mut App, why: String| match app.picker.as_mut() {
            Some(p) => p.note = Some((why, true)),
            None => app.notify(why, true),
        };
        if let Purpose::Lut(_) = purpose {
            let table = roots.iter().map(|r| PathBuf::from(r.as_ref())).find(|p| crate::files::is_table(p));
            match table {
                Some(t) => self.choose(t),
                None => refuse(self, "no colour table (.txt .lut .ctbl) among them".into()),
            }
            return;
        }
        // only the images: sidecars, `.img` halves and anything else chosen with them stay beside them in memory
        let (found, errors) = crate::files::expand_all(roots);
        let images: Vec<PathBuf> = found.into_iter().filter(|f| crate::files::is_image(f)).collect();
        let Some(first) = images.first().cloned() else {
            let why = errors.into_iter().next().unwrap_or_else(|| "no NIfTI, Analyze or MGH images among them".into());
            return refuse(self, why);
        };
        match purpose {
            Purpose::AddLayer => {
                let n = images.len();
                for (k, f) in images.into_iter().enumerate() {
                    self.add_layer(LayerSpec::new(f, Kind::Auto), k + 1 == n);
                }
            }
            _ => {
                let idx: Vec<usize> = images.into_iter().map(|f| self.append_file(f)).collect();
                self.show_file(idx[0]);
            }
        }
        self.browse_dir = first.parent().map(Path::to_path_buf);
        if self.picker.is_some() {
            self.close_picker();
        }
        if let Some(e) = errors.into_iter().next() {
            self.notify(e, true);
        }
    }

    /// The files a path / directory / glob from the picker expanded to, shown in the files tab. Opening, they replace
    /// the session's list: the file shown stays if it is among them; otherwise the first one opens. The picker stays
    /// open to choose from the new list.
    pub fn on_expanded(&mut self, r: Result<Vec<PathBuf>, String>) {
        let Some(p) = self.picker.as_mut() else { return };
        let list = match r {
            Err(e) => {
                p.note = Some((e, true));
                return;
            }
            Ok(list) => list,
        };
        let n = list.len();
        let more = if n >= crate::files::MAX_FILES { " (stopped there)" } else { "" };
        p.note = Some((format!("{n} file{}{more}", if n == 1 { "" } else { "s" }), false));
        p.query.clear();
        p.sel = 0;
        p.tab = Tab::Files;
        match p.purpose {
            // the picker's own list: the session's files are left alone
            Purpose::AddLayer => p.list = Some(list),
            Purpose::Lut(_) => {}
            Purpose::Open => {
                let current = self.files.get(self.file_idx).and_then(|f| list.iter().position(|g| g == f));
                self.files = list;
                match current {
                    Some(i) => {
                        self.file_idx = i;
                        self.want = None;
                    }
                    None => {
                        self.file_idx = 0;
                        self.want = Some(0);
                    }
                }
                p.sel = self.file_idx;
            }
        }
    }

    /// Start the requested file, unless a load is still running (it is dropped when it finishes, see `on_msg`).
    /// Returns the path and load id for `load::start`; the caller then sets `loading`.
    pub fn begin_load(&mut self) -> Option<(PathBuf, u64)> {
        if self.loading.is_some() {
            return None;
        }
        let i = self.want.take()?;
        if let Some(v) = &self.vol {
            self.carry = Some((v.canon.world(self.cursor), self.t));
        }
        self.vol = None;
        self.error = None;
        self.file_idx = i;
        self.file = self.files[i].display().to_string();
        self.zooms = [Zoom::default(); 3];
        self.meta_scroll = [0; 3];
        self.clear = true;
        self.load_id += 1;
        Some((self.files[i].clone(), self.load_id))
    }

    /// Attach terminal graphics (used by default once attached).
    pub fn set_gfx(&mut self, g: Option<Gfx>, note: Option<String>) {
        self.use_gfx = g.is_some();
        self.gfx = g;
        self.gfx_note = note;
    }

    /// The graphics renderer, if it is in use right now.
    pub fn graphics(&self) -> Option<&Gfx> {
        self.gfx.as_ref().filter(|_| self.use_gfx)
    }

    /// What the time-series plot, the gradients strip and the panes' gradient compass show: the image ←→ step (the
    /// selected layer when it is 4D, else the base), at the volume it shows. None without a base.
    pub fn series_src(&self) -> Option<Series<'_>> {
        let base = self.vol.as_deref()?;
        Some(match self.sel_4d_layer().and_then(|i| self.layers.get(i).map(|l| (i, l))) {
            Some((i, l)) => Series {
                vol: &l.vol,
                t: l.volume_index(self.t, base.nt),
                voxel: crate::render::layer::layer_voxel(base, &l.vol, self.cursor),
                layer: Some(i),
            },
            None => Series { vol: base, t: self.t, voxel: Some(self.cursor), layer: None },
        })
    }

    /// Whether the time-series plot goes under an image area of this size (the plotted image is 4D).
    pub fn ts_shown(&self, area: Rect) -> bool {
        self.show_ts && area.height >= TS_MIN_AREA && self.series_src().is_some_and(|s| s.vol.nt > 1)
    }

    /// Whether the gradients strip (diffusion files) goes under the time-series plot of an image area of this size.
    pub fn grad_shown(&self, area: Rect) -> bool {
        self.ts_shown(area)
            && area.height >= GRAD_MIN_AREA
            && self.series_src().is_some_and(|s| s.vol.gradients.is_some())
    }

    /// Planes drawn right now, in display order.
    pub fn shown(&self) -> Vec<Plane> {
        match self.zoom {
            Some(p) => vec![p],
            None if self.lightbox.is_some() => vec![self.active],
            None => Plane::ALL.into_iter().filter(|p| self.visible[p.index()]).collect(),
        }
    }

    fn focus(&mut self, p: Plane) {
        self.visible[p.index()] = true;
        self.active = p;
        self.meta_focus = false;
        self.set_win_focus(false);
        if self.zoom.is_some() {
            self.zoom = Some(p);
        }
    }

    /// Next (or previous) focus: the shown planes, then the metadata panel if it is open, then the window box
    /// under the layers panel if it is drawn.
    fn cycle(&mut self, back: bool) {
        #[derive(Clone, Copy, PartialEq)]
        enum Slot {
            Pane(Plane),
            Panel,
            Win,
        }
        let planes: Vec<Plane> = if self.zoom.is_some() || self.lightbox.is_some() {
            Plane::ALL.to_vec()
        } else {
            Plane::ALL.into_iter().filter(|p| self.visible[p.index()]).collect()
        };
        let mut slots: Vec<Slot> = planes.into_iter().map(Slot::Pane).collect();
        if self.meta.is_some() {
            slots.push(Slot::Panel);
            if self.meta == Some(Meta::Layers) && self.hits.borrow().win.is_some() {
                slots.push(Slot::Win);
            }
        }
        let n = slots.len();
        if n == 0 {
            return;
        }
        let now = if self.win_focused() {
            Slot::Win
        } else if self.meta_focus {
            Slot::Panel
        } else {
            Slot::Pane(self.active)
        };
        let cur = slots.iter().position(|s| *s == now).unwrap_or(0);
        match slots[if back { (cur + n - 1) % n } else { (cur + 1) % n }] {
            Slot::Pane(p) => self.focus(p),
            Slot::Panel => {
                self.meta_focus = true;
                self.set_win_focus(false);
            }
            Slot::Win => self.set_win_focus(true),
        }
    }

    fn hide_active(&mut self) {
        let shown = Plane::ALL.iter().filter(|p| self.visible[p.index()]).count();
        if shown <= 1 {
            return;
        }
        self.visible[self.active.index()] = false;
        let i = self.active.index();
        self.active = (1..3).map(|d| Plane::ALL[(i + d) % 3]).find(|q| self.visible[q.index()]).unwrap_or(self.active);
    }

    /// Move the cursor along a plane's normal.
    fn step_plane(&mut self, p: Plane, d: isize) {
        let Some(v) = &self.vol else { return };
        let a = p.normal();
        let n = v.canon.dims[a] as isize;
        self.cursor[a] = (self.cursor[a] as isize + d).clamp(0, n - 1) as usize;
    }

    /// Step the active plane's slice; in the lightbox, step from tile to tile.
    fn step_slice(&mut self, d: isize) {
        if self.lightbox.is_some() {
            self.lb_step(d);
        } else {
            self.step_plane(self.active, d);
        }
    }

    /// Move the cursor within the active pane by (dx, dy) voxels in screen directions (x right, y down), so it
    /// follows the image however it is drawn (radiological mirrors x). The slice and volume stay put. In the zoom
    /// view, the view pans just enough to keep the crosshair on screen.
    fn move_cursor(&mut self, dx: isize, dy: isize) {
        // the lightbox: through its grid, a tile at a time
        if self.lightbox.is_some() {
            let cols = self.hits.borrow().lb_cols.max(1) as isize;
            self.lb_step(dx + dy * cols);
            return;
        }
        let p = self.active;
        let Some(v) = &self.vol else { return };
        let dims = v.canon.dims;
        let (ax, ay) = p.axes();
        let (x, y) = p.cursor_xy(dims, self.cursor, self.radiological);
        let x = (x as isize + dx).clamp(0, dims[ax] as isize - 1) as usize;
        let y = (y as isize + dy).clamp(0, dims[ay] as isize - 1) as usize;
        self.cursor = p.from_xy(dims, self.cursor, x, y, self.radiological);
        if self.zoom == Some(p)
            && let (Some(view), Some((cx, cy))) = (self.main_view(p), self.cursor_display(p))
        {
            let z = self.zooms[p.index()].factor;
            let r = view.region;
            // the whole cursor voxel in view: its centre ± half a voxel
            let shift = |c: f64, lo: f64, hi: f64| {
                if c - 0.5 < lo {
                    c - 0.5 - lo
                } else if c + 0.5 > hi {
                    c + 0.5 - hi
                } else {
                    0.0
                }
            };
            let (sx, sy) = (shift(cx, r.x0, r.x1), shift(cy, r.y0, r.y1));
            if sx != 0.0 || sy != 0.0 {
                let c = view.frame.clamp_center(z, self.zoom_center(p));
                self.set_zoom(p, z, (c.0 + sx, c.1 + sy));
            }
        }
    }

    /// Step the selected image's volume (stopping playback): a 4D layer's own (pinning it there, so the base no longer moves it), else
    /// the base's.
    fn step_volume(&mut self, d: isize) {
        // a volume picked by hand stops playback there
        self.play = None;
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.t;
        if let Some(i) = self.sel_4d_layer()
            && let Some(l) = self.layers.get_mut(i)
        {
            let shown = l.volume_index(t, base_nt);
            l.t = LayerT::Fixed((shown as isize + d).clamp(0, l.vol.nt as isize - 1) as usize);
            return;
        }
        self.step_base_volume(d);
    }

    fn step_base_volume(&mut self, d: isize) {
        let Some(v) = &self.vol else { return };
        self.t = (self.t as isize + d).clamp(0, v.nt as isize - 1) as usize;
    }

    /// Show volume `t` of what ←→ step: the selected 4D layer (pinning it there), else the base.
    fn pick_volume(&mut self, t: usize) {
        match self.sel_4d_layer().and_then(|i| self.layers.get_mut(i)) {
            Some(l) => l.t = LayerT::Fixed(t.min(l.vol.nt - 1)),
            None => self.t = t,
        }
    }

    /// The selected layer (index into `layers`), if it has more than one volume.
    fn sel_4d_layer(&self) -> Option<usize> {
        let i = self.sel.checked_sub(1)?;
        self.layers.get(i).filter(|l| l.vol.nt > 1).map(|_| i)
    }

    /// `f` in the layers panel: a 4D layer follows the base's volume, or is pinned to the one it shows.
    fn toggle_follow(&mut self, i: usize) {
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.t;
        if let Some(l) = self.layers.get_mut(i) {
            l.t = match l.t {
                LayerT::Fixed(_) => LayerT::Follow,
                LayerT::Follow => LayerT::Fixed(l.volume_index(t, base_nt)),
            };
        }
    }

    /// Can layer `i` become the base (`m`)? Scalar layers only (the base is drawn through a window and colour map),
    /// and only while the base is shown and no other file is on its way.
    pub fn can_promote(&self, i: usize) -> bool {
        self.vol.is_some()
            && self.loading.is_none()
            && self.want.is_none()
            && self.layers.get(i).is_some_and(|l| !l.style.is_labels())
    }

    /// `m` in the layers panel: layer `i` and the base trade places. Each slot keeps its look (colour map, opacity,
    /// visibility, place in the stack); the windows go back to each image's automatic range. Every image keeps
    /// showing the volume it showed, and the cursor keeps its world position.
    fn promote(&mut self, i: usize) {
        if !self.can_promote(i) {
            return;
        }
        let Some(mut old) = self.vol.take() else { return };
        let (old_t, old_nt) = (self.t, old.nt);
        let mm = old.canon.world(self.cursor);
        // what each layer shows now, before the base changes under them
        let shown: Vec<usize> = self.layers.list().iter().map(|l| l.volume_index(old_t, old_nt)).collect();
        let Some(l) = self.layers.get_mut(i) else {
            self.vol = Some(old);
            return;
        };
        let kept_follow = l.t == LayerT::Follow && l.vol.nt == old_nt;
        std::mem::swap(&mut l.vol, &mut old);
        let new = old;
        let new_t = shown[i];
        l.t = if kept_follow { LayerT::Follow } else { LayerT::Fixed(old_t) };
        if let Style::Scalar { window, .. } = &mut l.style {
            let (lo, hi) = l.vol.overlay_range(old_t);
            *window = Window { lo, hi };
        }
        // the other layers that follow the base: pinned where the new base would move them
        for (j, l) in self.layers.iter_mut().enumerate() {
            if j != i && l.t == LayerT::Follow && l.volume_index(new_t, new.nt) != shown[j] {
                l.t = LayerT::Fixed(shown[j]);
            }
        }
        let same_grid = self.layers.get(i).is_some_and(|l| l.vol.canon.same_grid(&new.canon));
        self.cursor =
            new.canon.from_world(mm).map(|c| new.canon.nearest(c)).unwrap_or_else(|| new.canon.dims.map(|d| d / 2));
        self.t = new_t;
        self.window = Window { lo: new.range.0, hi: new.range.1 };
        if !same_grid {
            self.zooms = [Zoom::default(); 3];
        }
        self.meta_scroll = [0; 3];
        // the new base is a file of the session, as if opened; nothing is reloaded
        let abs = absolute(&new.path);
        self.file_idx = match self.files.iter().position(|f| absolute(f) == abs) {
            Some(k) => k,
            None => {
                self.files.push(new.path.clone());
                self.files.len() - 1
            }
        };
        self.file = self.files[self.file_idx].display().to_string();
        self.vol = Some(new);
        self.sel = 0;
        self.clear = true;
    }

    /// Open the panel on `m` and focus it; if it already shows `m`, focus it, or close it if it has the focus already
    /// (a panel left open while working in a pane is reached with its key, not closed by it).
    fn toggle_meta(&mut self, m: Meta) {
        if self.meta == Some(m) && self.meta_focus {
            self.meta = None;
            self.meta_focus = false;
        } else {
            self.meta = Some(m);
            self.meta_focus = true;
        }
        self.set_win_focus(false);
    }

    pub fn scroll_meta(&mut self, d: isize) {
        if let Some(m) = self.meta {
            let max = self.hits.borrow().panel_max;
            let s = &mut self.meta_scroll[m.index()];
            *s = ((*s).min(max) as isize).saturating_add(d).clamp(0, max as isize) as usize;
        }
    }

    /// Smallest window width worth allowing (relative to the selected image's data range).
    fn min_width(&self) -> f32 {
        self.sel_volume().map_or(1e-6, |v| ((v.minmax.1 - v.minmax.0).abs() * 1e-5).max(1e-6))
    }

    /// Set the selected layer's window (nothing for a label layer).
    fn set_window(&mut self, center: f32, width: f32) {
        let w = width.max(self.min_width());
        self.put_window(Window { lo: center - w / 2.0, hi: center + w / 2.0 });
    }

    /// Scale the window width around its centre (`f` < 1: more contrast).
    fn contrast(&mut self, f: f32) {
        let Some(win) = self.sel_window() else { return };
        self.set_window(win.center(), win.width() * f);
    }

    /// Shift the window centre by a fraction of its width (negative: brighter).
    fn level(&mut self, frac: f32) {
        let Some(win) = self.sel_window() else { return };
        self.set_window(win.center() + frac * win.width(), win.width());
    }

    fn reset_window(&mut self) {
        let w = match (self.selected(), &self.vol) {
            (None, Some(v)) => Some((v.range.0, v.range.1)),
            (Some(l), base) if !l.style.is_labels() => {
                let t = l.volume_index(self.t, base.as_ref().map_or(1, |b| b.nt));
                Some(l.vol.overlay_range(t))
            }
            _ => None,
        };
        if let Some((lo, hi)) = w {
            self.put_window(Window { lo, hi });
        }
    }

    /// The selected image's whole data range (min–max of its first volume) as the window.
    fn full_window(&mut self) {
        if self.sel_window().is_none() {
            return;
        }
        if let Some((lo, hi)) = self.sel_volume().map(|v| v.minmax).filter(|(lo, hi)| hi > lo) {
            self.put_window(Window { lo, hi });
        }
    }

    /// Set the selected layer's window to `lo`…`hi`, kept at least `min_width` wide.
    fn set_lo_hi(&mut self, lo: f32, hi: f32) {
        if lo.is_finite() && hi.is_finite() {
            let w = self.min_width();
            self.put_window(Window { lo, hi: hi.max(lo + w) });
        }
    }

    /// Is the window box under the layers panel focused?
    pub fn win_focused(&self) -> bool {
        self.win_focus && self.meta_focus && self.meta == Some(Meta::Layers)
    }

    /// Focus the window box (or give the focus back to the list); a value being typed is dropped either way.
    fn set_win_focus(&mut self, on: bool) {
        self.win_focus = on;
        if on {
            self.meta_focus = true;
        }
        self.win_edit.typing = None;
        self.win_edit.note = None;
    }

    /// The volume of the selected image the panes show.
    fn sel_shown_t(&self) -> usize {
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        match self.selected() {
            Some(l) => l.volume_index(self.t, base_nt),
            None => self.t,
        }
    }

    /// The histogram of the selected image's shown volume, for the window box; worked out once per image and
    /// volume.
    pub fn sel_histogram(&self) -> Option<crate::vol::Histogram> {
        let v = self.sel_volume()?;
        let t = self.sel_shown_t();
        let mut c = self.win_hist.borrow_mut();
        if !c.as_ref().is_some_and(|(p, ct, _)| *p == v.path && *ct == t) {
            *c = Some((v.path.clone(), t, v.histogram(t)));
        }
        c.as_ref().and_then(|x| x.2.clone())
    }

    /// The track a window drag in progress maps through (the window box draws with it, so the pointer stays on the
    /// handle it holds).
    pub fn win_drag_track(&self) -> Option<Track> {
        match self.drag {
            Some(Drag::WinEdge { track, .. } | Drag::WinShift { track, .. }) => Some(track),
            _ => None,
        }
    }

    /// Change `field` of the selected window by `d` steps: 1% of the window's width each (10% when `coarse`), or
    /// for the width, that factor around the centre. The steps shrink with the window, so a narrow window is
    /// adjusted as finely as a wide one.
    fn nudge_field(&mut self, field: WinField, d: f32, coarse: bool) {
        let Some(w) = self.sel_window() else { return };
        let f = if coarse { 0.1 } else { 0.01 };
        let step = d * f * w.width();
        match field {
            WinField::Lo => self.set_lo_hi((w.lo + step).min(w.hi - self.min_width()), w.hi),
            WinField::Hi => self.set_lo_hi(w.lo, w.hi + step),
            WinField::Center => self.set_window(w.center() + step, w.width()),
            WinField::Width => self.set_window(w.center(), w.width() * (1.0 + f).powf(d)),
        }
    }

    /// Enter on a value typed in the window box: set that field, or say what is wrong and keep the text.
    fn win_commit(&mut self) {
        let Some(text) = self.win_edit.typing.clone() else { return };
        let Some(w) = self.sel_window() else {
            self.win_edit.typing = None;
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            self.win_edit.typing = None;
            return;
        }
        let v = match text.parse::<f32>() {
            Ok(v) if v.is_finite() => v,
            _ => {
                self.win_edit.note = Some(format!("not a number: {text}"));
                return;
            }
        };
        let num = |x: f32| crate::ui::panes::num(x as f64);
        let err = match self.win_edit.field {
            WinField::Lo if v >= w.hi => Some(format!("lo must be below hi ({})", num(w.hi))),
            WinField::Hi if v <= w.lo => Some(format!("hi must be above lo ({})", num(w.lo))),
            WinField::Width if v <= 0.0 => Some("the width must be above 0".into()),
            WinField::Lo => {
                self.set_lo_hi(v, w.hi);
                None
            }
            WinField::Hi => {
                self.set_lo_hi(w.lo, v);
                None
            }
            WinField::Center => {
                self.set_window(v, w.width());
                None
            }
            WinField::Width => {
                self.set_window(w.center(), v);
                None
            }
        };
        match err {
            Some(e) => self.win_edit.note = Some(e),
            None => {
                self.win_edit.typing = None;
                self.win_edit.note = None;
            }
        }
    }

    /// Keys in the window box. Returns false for keys it leaves to the normal handling (`c`, `w`, `b`, `v`, Tab,
    /// …), never to the list's (so `d` can't remove a layer from here).
    fn window_key(&mut self, k: KeyEvent) -> bool {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(text) = self.win_edit.typing.as_mut() {
            match k.code {
                KeyCode::Enter => self.win_commit(),
                KeyCode::Esc => {
                    self.win_edit.typing = None;
                    self.win_edit.note = None;
                }
                KeyCode::Backspace => {
                    text.pop();
                    self.win_edit.note = None;
                }
                KeyCode::Char('u') if ctrl => {
                    text.clear();
                    self.win_edit.note = None;
                }
                KeyCode::Char(c) if !ctrl && (c.is_ascii_digit() || ".-+eE".contains(c)) => {
                    text.push(c);
                    self.win_edit.note = None;
                }
                // Tab and the like leave the box, dropping the value
                KeyCode::Tab | KeyCode::BackTab => return false,
                _ => {}
            }
            return true;
        }
        if k.code == KeyCode::Esc {
            self.set_win_focus(false);
            return true;
        }
        // a label map has no window: the box only says so
        if self.sel_window().is_none() {
            return false;
        }
        let field = self.win_edit.field;
        match k.code {
            // the fields run across the box: ←→ go along them, ↑↓ turn the value up or down (as the wheel does)
            KeyCode::Left => self.win_edit.field = field.step(-1),
            KeyCode::Right => self.win_edit.field = field.step(1),
            KeyCode::Up => self.nudge_field(field, 1.0, shift),
            KeyCode::Down => self.nudge_field(field, -1.0, shift),
            KeyCode::Enter => {
                // the exact value (the field shows it rounded), so Enter, Enter changes nothing
                let v = self.sel_window().map(|w| field.of(w)).unwrap_or(0.0);
                self.win_edit.typing = Some(v.to_string());
            }
            KeyCode::Char(c) if !ctrl && (c.is_ascii_digit() || ".-+".contains(c)) => {
                self.win_edit.typing = Some(c.to_string());
            }
            KeyCode::Char('r') => self.reset_window(),
            KeyCode::Char('f') => self.full_window(),
            _ => return false,
        }
        self.win_edit.note = None;
        true
    }

    /// The mouse on the window box: a click on a field selects it (again: type a value), the track's handles and
    /// the band between them drag, and the wheel nudges a field, or the end of the window nearest the pointer, by
    /// a fine step. Returns false for events it doesn't take.
    fn win_mouse(&mut self, m: MouseEvent) -> bool {
        let (col, row) = (m.column, m.row);
        match (m.kind, self.drag) {
            (MouseEventKind::Drag(MouseButton::Left), Some(Drag::WinEdge { hi, track })) => {
                if let Some(w) = self.sel_window() {
                    let v = track.value_at(col);
                    if hi {
                        self.set_lo_hi(w.lo, v.max(w.lo + self.min_width()));
                    } else {
                        self.set_lo_hi(v.min(w.hi - self.min_width()), w.hi);
                    }
                }
                return true;
            }
            (MouseEventKind::Drag(MouseButton::Left), Some(Drag::WinShift { col: c0, start, track })) => {
                let d = track.value_at(col) - track.value_at(c0);
                self.set_window(start.center() + d, start.width());
                return true;
            }
            (MouseEventKind::Up(_), Some(Drag::WinEdge { .. } | Drag::WinShift { .. })) => {
                self.drag = None;
                return true;
            }
            _ => {}
        }
        let Some(hit) = self.hits.borrow().win.clone() else { return false };
        let pos = (col, row).into();
        if !hit.area.contains(pos) {
            return false;
        }
        let field = hit.fields.iter().find(|f| f.1.contains(pos)).map(|f| f.0);
        let track = hit.track.filter(|t| t.rect.contains(pos));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let was = self.win_focused();
                if !was {
                    self.set_win_focus(true);
                }
                if let Some(f) = field {
                    if was && f == self.win_edit.field && self.win_edit.typing.is_none() {
                        // the field again: type a value
                        self.window_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    } else if f != self.win_edit.field {
                        self.win_edit.field = f;
                        self.win_edit.typing = None;
                        self.win_edit.note = None;
                    }
                } else if let (Some(t), Some(w)) = (track, self.sel_window()) {
                    self.win_edit.typing = None;
                    let (lc, hc) = (t.col_of(w.lo), t.col_of(w.hi));
                    let (dl, dh) = (col.abs_diff(lc), col.abs_diff(hc));
                    let v = t.value_at(col);
                    self.drag = if dl <= 1 && dl <= dh {
                        Some(Drag::WinEdge { hi: false, track: t })
                    } else if dh <= 1 {
                        Some(Drag::WinEdge { hi: true, track: t })
                    } else if v > w.lo && v < w.hi {
                        Some(Drag::WinShift { col, start: w, track: t })
                    } else {
                        // outside the window: its nearer end comes here, and follows from then on
                        let hi = v > w.hi;
                        if hi {
                            self.set_lo_hi(w.lo, v);
                        } else {
                            self.set_lo_hi(v, w.hi);
                        }
                        Some(Drag::WinEdge { hi, track: t })
                    };
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let d = if m.kind == MouseEventKind::ScrollUp { 1.0 } else { -1.0 };
                if let Some(f) = field {
                    self.nudge_field(f, d, false);
                } else if let (Some(t), Some(w)) = (track, self.sel_window()) {
                    let v = t.value_at(col);
                    let f = if (v - w.lo).abs() <= (v - w.hi).abs() { WinField::Lo } else { WinField::Hi };
                    self.nudge_field(f, d, false);
                }
            }
            _ => {}
        }
        true
    }

    /// The zoom view's last drawn geometry, if it shows plane `p`.
    fn main_view(&self, p: Plane) -> Option<ViewHit> {
        self.hits.borrow().zoom_main.filter(|v| v.plane == p)
    }

    /// Canonical (x, y) of a plane's axes ↔ display slice coordinates (continuous).
    fn to_display(&self, p: Plane, (cx, cy): (f64, f64)) -> (f64, f64) {
        let Some(v) = &self.vol else { return (cx, cy) };
        let (ax, ay) = p.axes();
        let (w, h) = (v.canon.dims[ax] as f64, v.canon.dims[ay] as f64);
        (if p.mirror_x(self.radiological) { w - cx } else { cx }, h - cy)
    }

    fn display_to_canonical(&self, p: Plane, d: (f64, f64)) -> (f64, f64) {
        // the mapping is its own inverse
        self.to_display(p, d)
    }

    /// Current view centre of plane `p` in display coordinates (slice centre if never set).
    pub fn zoom_center(&self, p: Plane) -> (f64, f64) {
        let Some(v) = &self.vol else { return (0.0, 0.0) };
        let (ax, ay) = p.axes();
        let c = self.zooms[p.index()].center.unwrap_or((v.canon.dims[ax] as f64 / 2.0, v.canon.dims[ay] as f64 / 2.0));
        self.to_display(p, c)
    }

    /// Set plane `p`'s zoom and centre (display coordinates), clamped against the last drawn view when known.
    fn set_zoom(&mut self, p: Plane, factor: f64, center: (f64, f64)) {
        let (factor, center) = match self.main_view(p) {
            Some(v) => {
                let f = factor.clamp(1.0, v.frame.max_zoom());
                (f, v.frame.clamp_center(f, center))
            }
            None => (factor.clamp(1.0, crate::render::view::MAX_ZOOM), center),
        };
        let c = self.display_to_canonical(p, center);
        self.zooms[p.index()] = Zoom { factor, center: Some(c) };
    }

    /// The crosshair's display position in plane `p` (centre of the cursor voxel).
    fn cursor_display(&self, p: Plane) -> Option<(f64, f64)> {
        let v = self.vol.as_ref()?;
        let (x, y) = p.cursor_xy(v.canon.dims, self.cursor, self.radiological);
        Some((x as f64 + 0.5, y as f64 + 0.5))
    }

    /// Zoom plane `p` by `f`, keeping `anchor` (display coordinates) fixed on screen. Without an anchor: the
    /// crosshair if it is in view, else the view centre.
    pub fn zoom_by(&mut self, p: Plane, f: f64, anchor: Option<(f64, f64)>) {
        let z0 = self.zooms[p.index()].factor;
        let c0 = match self.main_view(p) {
            Some(v) => v.frame.clamp_center(z0, self.zoom_center(p)),
            None => self.zoom_center(p),
        };
        let z1 = match self.main_view(p) {
            Some(v) => (z0 * f).clamp(1.0, v.frame.max_zoom()),
            None => (z0 * f).clamp(1.0, crate::render::view::MAX_ZOOM),
        };
        let a = anchor.unwrap_or_else(|| {
            let cur = self.cursor_display(p);
            let visible = |(x, y): (f64, f64)| {
                self.main_view(p)
                    .is_some_and(|v| x >= v.region.x0 && x <= v.region.x1 && y >= v.region.y0 && y <= v.region.y1)
            };
            match cur {
                Some(c) if self.crosshair && (visible(c) || self.main_view(p).is_none()) => c,
                _ => c0,
            }
        });
        let k = z0 / z1;
        self.set_zoom(p, z1, (a.0 + (c0.0 - a.0) * k, a.1 + (c0.1 - a.1) * k));
    }

    /// Pan plane `p` by fractions of the visible extent.
    fn pan(&mut self, p: Plane, fx: f64, fy: f64) {
        let z = self.zooms[p.index()].factor;
        let Some(v) = self.main_view(p) else { return };
        let (ex, ey) = v.frame.extent(z);
        let c = v.frame.clamp_center(z, self.zoom_center(p));
        self.set_zoom(p, z, (c.0 + fx * ex, c.1 + fy * ey));
    }

    fn center_on_cursor(&mut self, p: Plane) {
        if let Some(c) = self.cursor_display(p) {
            let z = self.zooms[p.index()].factor;
            self.set_zoom(p, z, c);
        }
    }

    /// Open (or close) the zoom view on the active plane.
    pub fn handle_key(&mut self, k: KeyEvent) {
        // Ctrl-L: redraw the whole screen (the usual terminal convention), whatever else is going on
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('l')) {
            self.clear = true;
            return;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c')) {
            self.quit = true;
            return;
        }
        if self.goto.is_some() {
            self.goto_key(k);
            return;
        }
        if self.jump.is_some() {
            self.jump_key(k, web_time::Instant::now());
            return;
        }
        // a menu opened over the picker has the keys until it closes; F10 opens the menus over the picker too
        if self.menu.is_some() {
            self.menu_key(k);
            return;
        }
        if self.picker.is_some() && !self.show_help && !self.show_about {
            if k.code == KeyCode::F(10) {
                self.open_menu(0);
            } else {
                self.picker_key(k);
            }
            return;
        }
        if self.show_help || self.show_about {
            // any key closes help (or About); q still quits. Images under the overlay must be sent again.
            self.show_help = false;
            self.show_about = false;
            self.clear = self.graphics().is_some();
            if matches!(k.code, KeyCode::Char('q')) {
                self.quit = true;
            }
            return;
        }
        // F10: the menus, whatever has the focus
        if k.code == KeyCode::F(10) {
            self.open_menu(0);
            return;
        }
        if self.win_focused() {
            if self.window_key(k) {
                return;
            }
        } else if self.meta_focus && self.meta == Some(Meta::Layers) && self.layers_key(k) {
            return;
        }
        if self.meta_focus && self.meta.is_some() && !self.win_focused() {
            let handled = match k.code {
                KeyCode::Up => Some(-1),
                KeyCode::Down => Some(1),
                KeyCode::PageUp => Some(-15),
                KeyCode::PageDown | KeyCode::Char(' ') => Some(15),
                KeyCode::Home => Some(isize::MIN / 2),
                KeyCode::End => Some(isize::MAX / 2),
                _ => None,
            };
            if let Some(d) = handled {
                self.scroll_meta(d);
                return;
            }
        }
        if let Some(p) = self.zoom
            && k.modifiers.contains(KeyModifiers::SHIFT)
        {
            let pan = match k.code {
                KeyCode::Left => Some((-0.1, 0.0)),
                KeyCode::Right => Some((0.1, 0.0)),
                KeyCode::Up => Some((0.0, -0.1)),
                KeyCode::Down => Some((0.0, 0.1)),
                _ => None,
            };
            if let Some((fx, fy)) = pan {
                self.pan(p, fx, fy);
                return;
            }
        }
        match k.code {
            // Esc stops playback before it closes anything (or quits)
            KeyCode::Esc if self.play.is_some() => self.play = None,
            KeyCode::Esc if self.meta.is_some() => {
                self.meta = None;
                self.meta_focus = false;
            }
            // back to the view this one was opened from (Backspace too, which only steps back through views)
            KeyCode::Esc | KeyCode::Backspace if self.view() != View::Panes => self.go_back(),
            // the lightbox: a row of tiles, or the first / last tile
            KeyCode::PageUp if self.lightbox.is_some() => self.move_cursor(0, 1),
            KeyCode::PageDown if self.lightbox.is_some() => self.move_cursor(0, -1),
            // nothing left to close: say how to quit rather than quit (Esc is pressed again and again to back out of
            // things, and one press too many would lose the layers, the window and the position)
            KeyCode::Esc => self.notify("nothing to close · q quits", false),
            KeyCode::Tab => self.cycle(false),
            KeyCode::BackTab => self.cycle(true),
            KeyCode::PageUp => self.step_slice(10),
            KeyCode::PageDown => self.step_slice(-10),
            KeyCode::Home => self.step_slice(isize::MIN / 2),
            KeyCode::End => self.step_slice(isize::MAX / 2),
            // vim-style: move the cursor in the active pane (Ctrl/Alt chords are not these keys)
            KeyCode::Char(c @ ('h' | 'j' | 'k' | 'l'))
                if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                let (dx, dy) = match c {
                    'h' => (-1, 0),
                    'l' => (1, 0),
                    'j' => (0, 1),
                    _ => (0, -1),
                };
                self.move_cursor(dx, dy);
            }
            KeyCode::Char(']') => self.step_volume(10),
            KeyCode::Char('[') => self.step_volume(-10),
            // everything else the menus offer too
            _ => {
                if let Some(a) = Action::from_key(k)
                    && self.allowed(a)
                {
                    self.act(a);
                }
            }
        }
    }

    /// Whether the key for `a` does anything right now (some keys only mean something in one view).
    fn allowed(&self, a: Action) -> bool {
        use Action::*;
        match a {
            GoTo | AddLayer => self.vol.is_some(),
            HidePane => self.zoom.is_none() && self.lightbox.is_none(),
            ZoomOut | ZoomFit => self.zoom.is_some() || self.lightbox.is_some(),
            Centre => self.zoom.is_some(),
            // the grid goes over one view
            Jump => self.lightbox.is_none(),
            Graphics => self.gfx.is_some(),
            TimeSeries => self.series_src().is_some_and(|s| s.vol.nt > 1),
            // speed and direction change what is playing (and nothing while paused)
            Forward | Backward => self.play.is_some(),
            _ => true,
        }
    }

    /// `Y`: a link to this view for the host to put on the clipboard (`want_clipboard`); with nowhere to link to
    /// (no `share`: the terminal without $VOXBOX_SHARE_URL), the `voxbox` command that opens it, with absolute paths.
    fn copy_link(&mut self) {
        let r = match &self.share {
            Some(share) => {
                crate::link::Link::of_app(self, |p| share.source(p)).map(|l| (l.encode(&share.base), "link"))
            }
            None => crate::link::Link::of_app(self, |p| absolute(p).to_str().map(String::from))
                .map(|l| (l.command(), "command")),
        };
        match r {
            Ok((text, what)) => {
                self.want_clipboard = Some(text);
                self.notify(format!("{what} to open this view copied"), false);
            }
            Err(e) => self.notify(e, true),
        }
    }

    /// Whether a menu offers `a` right now (greyed out otherwise): its key would do something useful.
    pub fn enabled(&self, a: Action) -> bool {
        use Action::*;
        if !self.allowed(a) {
            return false;
        }
        let vol = self.vol.is_some();
        match a {
            Open | Quit | Keys | About => true,
            NextFile => self.want.unwrap_or(self.file_idx) + 1 < self.files.len(),
            PrevFile => self.files.len() > 1 && self.want.unwrap_or(self.file_idx) > 0,
            HidePane => vol && self.visible.iter().filter(|v| **v).count() > 1,
            ShowAll => vol && (self.zoom.is_some() || self.lightbox.is_some() || self.visible.contains(&false)),
            MoreContrast | LessContrast | Brighter | Darker | ResetWindow | WindowBox => {
                vol && self.sel_window().is_some()
            }
            NextVolume | PrevVolume | Play => self.can_play(),
            Forward => self.play.is_some() && self.fps < play_max(),
            Backward => self.play.is_some() && self.fps > -play_max(),
            Sidecar => self.vol.as_ref().is_some_and(|v| v.sidecar.is_some()),
            ToggleLayers | LayerStrip => vol && !self.layers.is_empty(),
            _ => vol,
        }
    }

    /// Whether `a` is a setting that is on right now (a menu shows a tick); None for actions that aren't settings.
    pub fn checked(&self, a: Action) -> Option<bool> {
        use Action::*;
        Some(match a {
            Zoom => self.zoom.is_some(),
            Lightbox => self.lightbox.is_some(),
            Crosshair => self.crosshair,
            PlaneColors => self.plane_colors,
            TimeSeries => self.show_ts,
            LayerStrip => self.show_strip,
            Graphics => self.use_gfx,
            Smooth => self.smooth,
            Radiological => self.radiological,
            Play => self.play.is_some(),
            HeaderInfo => self.meta == Some(Meta::Header),
            Sidecar => self.meta == Some(Meta::Sidecar),
            LayersPanel => self.meta == Some(Meta::Layers),
            ToggleSelected => self.selected().map_or(self.layers.base().visible, |l| l.visible),
            ToggleLayers => self.layers.list().iter().any(|l| l.visible),
            _ => return None,
        })
    }

    /// Do `a`, as its key does.
    pub fn act(&mut self, a: Action) {
        use Action::*;
        match a {
            Open => self.open_picker(Purpose::Open),
            AddLayer => self.open_picker(Purpose::AddLayer),
            NextFile => self.step_file(1),
            PrevFile => self.step_file(-1),
            Snapshot => self.save_snapshot(),
            CopyLink => self.copy_link(),
            Quit => self.quit = true,
            Zoom if self.zoom.is_some() => self.go_back(),
            Zoom => self.go(View::Zoom),
            Lightbox if self.lightbox.is_some() => self.go_back(),
            Lightbox => self.go(View::Lightbox),
            // the lightbox: bigger tiles (fewer columns), smaller ones, or as many as suit the screen
            ZoomIn if self.lightbox.is_some() => self.lb_cols(-1),
            ZoomOut if self.lightbox.is_some() => self.lb_cols(1),
            ZoomFit if self.lightbox.is_some() => {
                if let Some(l) = self.lightbox.as_mut() {
                    l.cols = None
                }
            }
            ZoomIn => {
                if self.zoom.is_none() {
                    // from the normal view: open zoom view on the active plane, zooming in on the cursor
                    self.go(View::Zoom);
                    if self.zooms[self.active.index()].factor <= 1.0
                        && let Some(c) = self.cursor_display(self.active)
                    {
                        self.set_zoom(self.active, 1.0, c);
                    }
                }
                self.zoom_by(self.active, 1.25, None);
            }
            ZoomOut => self.zoom_by(self.active, 0.8, None),
            ZoomFit => self.zooms[self.active.index()] = self::Zoom::default(),
            Centre => self.center_on_cursor(self.active),
            Crosshair => self.crosshair = !self.crosshair,
            PlaneColors => {
                self.plane_colors = !self.plane_colors;
                self.notify(
                    if self.plane_colors {
                        "plane colours: sagittal red, coronal green, axial blue (P: off)"
                    } else {
                        "plane colours off: one crosshair colour (P: on)"
                    },
                    false,
                );
            }
            HidePane => self.hide_active(),
            ShowAll => {
                self.visible = [true; 3];
                self.back.clear();
                self.show(View::Panes);
            }
            TimeSeries => {
                self.show_ts = !self.show_ts;
                // the panes change size: images must be sent again
                self.clear = self.graphics().is_some();
            }
            LayerStrip => {
                self.show_strip = !self.show_strip;
                self.clear = self.graphics().is_some();
                // the strip only shows where it fits: say so, so turning it on with nothing appearing isn't a puzzle
                self.notify(
                    match (self.show_strip, self.layers.is_empty()) {
                        (false, _) => "layer thumbnails off (u: on)",
                        (true, true) => "layer thumbnails on: shown once a layer is added (a)",
                        (true, false) => "layer thumbnails on: each image on its own, where there is room",
                    },
                    false,
                );
            }
            Graphics => {
                self.use_gfx = !self.use_gfx;
                self.clear = true;
            }
            // `s` / `S` and `r` / `R` are a Shift apart: say what changed, so a slip is noticed
            Smooth => {
                self.smooth = !self.smooth;
                self.notify(
                    if self.smooth {
                        "bilinear: smoothed for display (s: crisp voxels)"
                    } else {
                        "crisp voxels: the values as stored"
                    },
                    false,
                );
            }
            Radiological => {
                self.radiological = !self.radiological;
                self.notify(
                    if self.radiological {
                        "radiological: the patient's right is on the screen's left (R: neurological)"
                    } else {
                        "neurological: the patient's right is on the screen's right (R: radiological)"
                    },
                    false,
                );
            }
            NextCmap => self.cycle_cmap(false),
            PrevCmap => self.cycle_cmap(true),
            MoreContrast => self.contrast(0.85),
            LessContrast => self.contrast(1.0 / 0.85),
            Brighter => self.level(-0.05),
            Darker => self.level(0.05),
            // as a click on the window in the header
            WindowBox => {
                self.meta = Some(Meta::Layers);
                self.set_win_focus(true);
            }
            ResetWindow => self.reset_window(),
            GoTo => self.goto = Some(Goto::default()),
            Jump => self.start_jump(),
            FocusAxial => self.focus(Plane::Axial),
            FocusCoronal => self.focus(Plane::Coronal),
            FocusSagittal => self.focus(Plane::Sagittal),
            NextSlice => self.step_slice(1),
            PrevSlice => self.step_slice(-1),
            // a 3D image has one volume: say what the keys are for rather than do nothing (←→ are left and right
            // on most keyboards' arrows, but move the cursor only as h l)
            NextVolume | PrevVolume | Play if self.vol.is_some() && !self.can_play() => {
                self.notify("one volume: ←→ and Space step through 4D images · h l move the cursor", false)
            }
            NextVolume => self.step_volume(1),
            PrevVolume => self.step_volume(-1),
            Play => self.toggle_play(),
            Forward => self.play_speed(1),
            Backward => self.play_speed(-1),
            HeaderInfo => self.toggle_meta(Meta::Header),
            Sidecar => self.toggle_meta(Meta::Sidecar),
            LayersPanel => self.toggle_meta(Meta::Layers),
            // the selected image (the base too); V: every layer over it
            ToggleSelected => self.toggle_selected(),
            ToggleLayers => self.toggle_visible(None),
            Keys => self.show_help = true,
            About => self.show_about = true,
        }
    }

    /// Open menu `top` (of `action::MENUS`) on its first row that can be picked. Images are sent again around the box.
    pub fn open_menu(&mut self, top: usize) {
        let top = top % MENUS.len();
        let item = self.menu_step(top, None, 1).unwrap_or(0);
        if self.menu.is_none_or(|m| m.top != top) {
            self.clear = self.graphics().is_some();
        }
        self.menu = Some(MenuOpen { top, item });
    }

    /// Close the open menu (images under it are sent again).
    pub fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.clear = self.graphics().is_some();
        }
    }

    /// The next row of menu `top` that can be picked, `d` (±1) from `from` (None: from the edge), wrapping around.
    fn menu_step(&self, top: usize, from: Option<usize>, d: isize) -> Option<usize> {
        let items = MENUS[top].1;
        let n = items.len() as isize;
        let start = from.map_or(if d > 0 { -1 } else { n }, |i| i as isize);
        (1..=n)
            .map(|s| (start + d * s).rem_euclid(n) as usize)
            .find(|&i| items[i].action().is_some_and(|a| self.enabled(a)))
    }

    /// Pick row `item` of the open menu: its action, if it can be picked now, and the menu closes.
    fn menu_pick(&mut self, item: usize) {
        let Some(m) = self.menu else { return };
        let Some(a) = MENUS[m.top].1.get(item).and_then(|i| i.action()).filter(|a| self.enabled(*a)) else {
            return;
        };
        self.close_menu();
        // a ticked panel item unticks: the panel closes, wherever the focus is (its key focuses it first)
        if matches!(a, Action::HeaderInfo | Action::Sidecar | Action::LayersPanel) && self.checked(a) == Some(true) {
            self.meta = None;
            self.meta_focus = false;
            self.set_win_focus(false);
            return;
        }
        self.act(a);
    }

    /// Keys while a menu is open: arrows move, Enter / Space picks, Esc / F10 closes; other keys do nothing.
    fn menu_key(&mut self, k: KeyEvent) {
        let Some(m) = self.menu else { return };
        match k.code {
            KeyCode::Esc | KeyCode::F(10) => self.close_menu(),
            KeyCode::Left => self.open_menu(m.top + MENUS.len() - 1),
            KeyCode::Right => self.open_menu(m.top + 1),
            KeyCode::Up | KeyCode::Down => {
                let d = if k.code == KeyCode::Up { -1 } else { 1 };
                if let Some(item) = self.menu_step(m.top, Some(m.item), d) {
                    self.menu = Some(MenuOpen { item, ..m });
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.menu_pick(m.item),
            _ => {}
        }
    }

    /// The mouse while a menu is open or on the menubar; true when it took the event.
    fn menu_mouse(&mut self, m: MouseEvent) -> bool {
        let pos = (m.column, m.row).into();
        let (title, item, inside) = {
            let h = self.hits.borrow();
            (
                h.menu_titles.iter().find(|t| t.0.contains(pos)).map(|t| t.1),
                h.menu_items.iter().find(|t| t.0.contains(pos)).map(|t| t.1),
                h.menu_drop.is_some_and(|r| r.contains(pos)),
            )
        };
        let Some(open) = self.menu else {
            // closed: a click on a title opens that menu
            if m.kind == MouseEventKind::Down(MouseButton::Left)
                && let Some(t) = title
            {
                self.open_menu(t);
                return true;
            }
            return false;
        };
        match m.kind {
            // the pointer over another title opens that menu instead; over a row, highlights it
            MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                if let Some(t) = title.filter(|t| *t != open.top) {
                    self.open_menu(t);
                } else if let Some(i) = item.filter(|i| MENUS[open.top].1[*i].action().is_some_and(|a| self.enabled(a)))
                {
                    self.menu = Some(MenuOpen { item: i, ..open });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => match (title, item) {
                (Some(t), _) if t == open.top => self.close_menu(),
                (Some(t), _) => self.open_menu(t),
                (None, Some(i)) => self.menu_pick(i),
                // a separator or a greyed-out row: the menu stays open
                (None, None) if inside => {}
                (None, None) => self.close_menu(),
            },
            MouseEventKind::Down(_) if !inside && title.is_none() => self.close_menu(),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let d = if m.kind == MouseEventKind::ScrollUp { -1 } else { 1 };
                if let Some(item) = self.menu_step(open.top, Some(open.item), d) {
                    self.menu = Some(MenuOpen { item, ..open });
                }
            }
            _ => {}
        }
        true
    }

    /// Pane (and its image geometry) under a cell.
    /// The image whose layer strip label is under (col, row), as a layer selection.
    fn strip_label_at(&self, col: u16, row: u16) -> Option<usize> {
        let hits = self.hits.borrow();
        hits.strip_labels.iter().find(|(_, r)| r.contains((col, row).into())).map(|l| l.0)
    }

    /// The layer strip thumbnail under (col, row): the image it shows (a layer selection), its plane and geometry.
    fn strip_at(&self, col: u16, row: u16) -> Option<(usize, Plane, ImageGeom)> {
        let hits = self.hits.borrow();
        hits.strip.iter().find(|(_, _, r, _)| r.contains((col, row).into())).map(|(s, p, _, g)| (*s, *p, *g))
    }

    /// The geometry of the layer strip's thumbnail of image `sel` in plane `p`, as last drawn.
    fn thumb_geom(&self, sel: usize, p: Plane) -> Option<ImageGeom> {
        self.hits.borrow().strip.iter().find(|t| t.0 == sel && t.1 == p).map(|t| t.3)
    }

    fn pane_at(&self, col: u16, row: u16) -> Option<(Plane, Option<ImageGeom>)> {
        let hits = self.hits.borrow();
        hits.panes.iter().find(|(_, r, _)| r.contains((col, row).into())).map(|(p, _, g)| (*p, *g))
    }

    fn geom_of(&self, p: Plane) -> Option<ImageGeom> {
        self.hits.borrow().panes.iter().find(|(q, _, _)| *q == p).and_then(|(_, _, g)| *g)
    }

    /// Put the cursor on the voxel under (col, row) in plane `p`.
    fn point(&mut self, p: Plane, g: ImageGeom, col: u16, row: u16) {
        let Some(v) = &self.vol else { return };
        let (x, y) = g.voxel(col, row);
        self.cursor = p.from_xy(v.canon.dims, self.cursor, x, y, self.radiological);
    }

    /// Mouse in the lightbox: a click on a tile goes to its slice (and the point clicked), a drag follows the pointer
    /// on that tile, a double-click opens the zoom view there, the wheel steps from tile to tile. Returns false for
    /// events it doesn't take (right-drag window/level) so the normal handling applies.
    fn lightbox_mouse(&mut self, m: MouseEvent, double: bool) -> bool {
        if self.lightbox.is_none() {
            return false;
        }
        let (col, row) = (m.column, m.row);
        let p = self.active;
        let n = p.normal();
        let (inside, tile) = {
            let h = self.hits.borrow();
            let pos = (col, row).into();
            (
                h.panes.iter().any(|(_, r, _)| r.contains(pos)),
                h.tiles.iter().position(|t| t.1.contains(pos)).map(|i| (i, h.tiles[i])),
            )
        };
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if inside => {
                self.meta_focus = false;
                self.lb_step(if m.kind == MouseEventKind::ScrollUp { 1 } else { -1 });
                true
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((i, (sl, _, g))) = tile else { return inside };
                self.meta_focus = false;
                self.set_win_focus(false);
                self.cursor[n] = sl;
                self.point(p, g, col, row);
                self.drag = Some(Drag::Tile(i));
                if double {
                    self.drag = None;
                    self.go(View::Zoom);
                }
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(Drag::Tile(i)) = self.drag else { return false };
                let t = self.hits.borrow().tiles.get(i).copied();
                if let Some((sl, _, g)) = t {
                    self.cursor[n] = sl;
                    self.point(p, g, col, row);
                }
                true
            }
            _ => false,
        }
    }

    /// Mouse in the zoom view: wheel zooms at the pointer, drag pans, click moves the cursor; on the overview,
    /// click/drag moves the box and the wheel steps slices. Returns false for events it doesn't take (right-drag
    /// window/level, the panel) so the normal handling applies.
    fn zoom_mouse(&mut self, m: MouseEvent, double: bool) -> bool {
        let (col, row) = (m.column, m.row);
        let (main, thumb) = {
            let h = self.hits.borrow();
            (h.zoom_main, h.zoom_thumb)
        };
        let at = |v: Option<ViewHit>| v.filter(|v| v.pane.contains((col, row).into()));
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = m.kind == MouseEventKind::ScrollUp;
                if let Some(v) = at(main) {
                    self.zoom_by(v.plane, if up { 1.25 } else { 0.8 }, Some(v.geom.point(col, row)));
                } else if let Some(v) = at(thumb) {
                    self.step_plane(v.plane, if up { 1 } else { -1 });
                } else {
                    return false;
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if double && at(main).is_some() {
                    // back to the view this one was opened from
                    self.drag = None;
                    self.go_back();
                } else if let Some(v) = at(main) {
                    let z = self.zooms[v.plane.index()].factor;
                    let start = v.frame.clamp_center(z, self.zoom_center(v.plane));
                    self.drag = Some(Drag::Pan { col, row, start, moved: false });
                } else if let Some(v) = at(thumb) {
                    self.drag = Some(Drag::Overview);
                    self.overview_to(v, col, row);
                } else {
                    return false;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some(Drag::Pan { col: c0, row: r0, start, moved }) => {
                    let Some(v) = main else { return true };
                    let (dc, dr) = (col as f64 - c0 as f64, row as f64 - r0 as f64);
                    if moved || dc != 0.0 || dr != 0.0 {
                        let (kx, ky) = v.geom.voxels_per_cell();
                        let z = self.zooms[v.plane.index()].factor;
                        self.set_zoom(v.plane, z, (start.0 - dc * kx, start.1 - dr * ky));
                        self.drag = Some(Drag::Pan { col: c0, row: r0, start, moved: true });
                    }
                }
                Some(Drag::Overview) => {
                    if let Some(v) = thumb {
                        self.overview_to(v, col, row);
                    }
                }
                _ => return false,
            },
            MouseEventKind::Up(MouseButton::Left) => match self.drag.take() {
                Some(Drag::Pan { col: c0, row: r0, moved: false, .. }) => {
                    // a click: move the cursor to the voxel under the pointer
                    if let Some(v) = main {
                        self.point(v.plane, v.geom, c0, r0);
                    }
                }
                Some(_) => {}
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// Mouse on the time-series plot: click or drag picks the volume, the wheel steps it (either stops playback).
    /// Returns false for events
    /// it doesn't take.
    fn ts_mouse(&mut self, m: MouseEvent, at: Option<TsHit>) -> bool {
        let dragging = self.drag == Some(Drag::Volume);
        let pause = matches!(
            (m.kind, at),
            (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::Down(MouseButton::Left), Some(_))
        );
        if pause {
            // a volume picked by hand stops playback there
            self.play = None;
        }
        match (m.kind, at) {
            // the plot shows what ←→ step (`series_src`): the selected 4D layer, else the base
            (MouseEventKind::ScrollUp, Some(_)) => self.step_volume(1),
            (MouseEventKind::ScrollDown, Some(_)) => self.step_volume(-1),
            (MouseEventKind::Down(MouseButton::Left), Some(h)) => {
                self.pick_volume(h.volume_at(m.column));
                self.drag = Some(Drag::Volume);
            }
            (MouseEventKind::Drag(MouseButton::Left), _) if dragging => {
                let last = self.hits.borrow().ts;
                if let Some(h) = last {
                    self.pick_volume(h.volume_at(m.column));
                }
            }
            (MouseEventKind::Up(_), _) if dragging => self.drag = None,
            _ => return false,
        }
        true
    }

    /// Centre the zoomed view on the overview position under (col, row).
    fn overview_to(&mut self, thumb: ViewHit, col: u16, row: u16) {
        let (x, y) = thumb.geom.point(col, row);
        let (x, y) = (x.clamp(0.0, thumb.frame.w as f64), y.clamp(0.0, thumb.frame.h as f64));
        let z = self.zooms[thumb.plane.index()].factor;
        self.set_zoom(thumb.plane, z, (x, y));
    }

    /// A left click at (col, row) now: is it the second of a double-click? (Same row, at most a column apart,
    /// within [`DOUBLE_CLICK`].) A double-click is consumed, so a third click starts afresh.
    fn double_click(&mut self, col: u16, row: u16) -> bool {
        let now = web_time::Instant::now();
        let double = self.last_click.is_some_and(|(t, c, r)| {
            r == row && c.abs_diff(col) <= 1 && now.saturating_duration_since(t) <= DOUBLE_CLICK
        });
        self.last_click = if double { None } else { Some((now, col, row)) };
        double
    }

    /// A drag begun on a layers panel row: the selected image follows the pointer through the stack (row by row, as
    /// ⇧↑↓ moves it), staying in the top or bottom row shown when the pointer goes past them. False for events it
    /// doesn't take.
    fn layer_drag(&mut self, m: MouseEvent) -> bool {
        if self.drag != Some(Drag::Layer) {
            return false;
        }
        match m.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                let target = {
                    let h = self.hits.borrow();
                    let at = h.layer_stack.iter().find(|(_, y)| *y == m.row).map(|s| s.0);
                    let top = h.layer_stack.iter().min_by_key(|s| s.1).copied();
                    let bottom = h.layer_stack.iter().max_by_key(|s| s.1).copied();
                    at.or(match (top, bottom) {
                        (Some((r, y)), _) if m.row < y => Some(r),
                        (_, Some((r, y))) if m.row > y => Some(r),
                        _ => None,
                    })
                };
                if let Some(t) = target.map(|t| t.min(self.layers.rows() - 1)) {
                    loop {
                        let cur = self.layers.row_of(self.sel);
                        if cur == t {
                            break;
                        }
                        // rows are listed bottom of the stack first: up the panel is down the stack
                        self.sel = self.layers.shift(self.sel, t < cur);
                        if self.layers.row_of(self.sel) == cur {
                            break;
                        }
                    }
                }
            }
            MouseEventKind::Up(_) => self.drag = None,
            _ => return false,
        }
        true
    }

    pub fn handle_mouse(&mut self, m: MouseEvent) {
        let (col, row) = (m.column, m.row);
        if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Drag(_)) {
            self.hover = Some((col, row));
            if m.kind == MouseEventKind::Moved {
                if self.menu.is_some() {
                    self.menu_mouse(m);
                }
                return;
            }
        }
        let double = m.kind == MouseEventKind::Down(MouseButton::Left) && self.double_click(col, row);
        if self.show_help || self.show_about {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.show_help = false;
                self.show_about = false;
                self.clear = self.graphics().is_some();
            }
            return;
        }
        // the menubar, and the open menu (which takes every event until it closes); over the picker too
        if self.goto.is_none() && self.jump.is_none() && self.menu_mouse(m) {
            return;
        }
        // a key hint: the click is that keypress (in the panel, with the panel focused, as its keys need)
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let (key, in_panel) = {
                let h = self.hits.borrow();
                let pos = (col, row).into();
                (h.keys.iter().find(|k| k.0.contains(pos)).map(|k| k.1), h.panel.is_some_and(|r| r.contains(pos)))
            };
            if let Some(k) = key {
                if in_panel && self.picker.is_none() && self.goto.is_none() {
                    self.meta_focus = true;
                    self.set_win_focus(false);
                }
                self.handle_key(k);
                return;
            }
        }
        if self.goto.is_some() {
            return;
        }
        // a click in the magnifier puts the cursor there and ends jump mode (without a drag: the magnifier goes, and
        // what comes back under the pointer is another pane); a double-click can't then open the zoom view
        if self.jump.is_some() && m.kind == MouseEventKind::Down(MouseButton::Left) {
            let mag = self.hits.borrow().jump_mag.filter(|(r, _)| r.contains((col, row).into()));
            if let (Some((_, g)), Some(j)) = (mag, &self.jump) {
                let p = j.plane;
                self.point(p, g, col, row);
                self.end_jump();
                self.last_click = None;
                return;
            }
        }
        // any other click, or the wheel, ends jump mode where it got to, then does what it always does
        if self.jump.is_some() && !matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) {
            self.end_jump();
        }
        if self.picker.is_some() {
            match m.kind {
                MouseEventKind::ScrollUp => self.picker_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
                MouseEventKind::ScrollDown => self.picker_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
                MouseEventKind::Down(MouseButton::Left) => self.picker_click(col, row, double),
                _ => {}
            }
            return;
        }
        if self.win_mouse(m) || self.layer_drag(m) {
            return;
        }
        // the window in the header: open the window box (under the layers panel) to adjust it
        if m.kind == MouseEventKind::Down(MouseButton::Left)
            && self.hits.borrow().header_window.is_some_and(|r| r.contains((col, row).into()))
        {
            self.meta = Some(Meta::Layers);
            self.set_win_focus(true);
            return;
        }
        let in_panel = self.hits.borrow().panel.is_some_and(|r| r.contains((col, row).into()));
        // the plot or the gradients strip under it: both pick the volume
        let ts = {
            let h = self.hits.borrow();
            [h.ts, h.grad].into_iter().flatten().find(|h| h.panel.contains((col, row).into()))
        };
        if !in_panel
            && ts.is_none()
            && self.drag != Some(Drag::Volume)
            && self.zoom.is_some()
            && self.zoom_mouse(m, double)
        {
            return;
        }
        if !in_panel && ts.is_none() && self.drag != Some(Drag::Volume) && self.lightbox_mouse(m, double) {
            return;
        }
        if self.ts_mouse(m, ts) {
            return;
        }
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = m.kind == MouseEventKind::ScrollUp;
                if in_panel {
                    self.scroll_meta(if up { -3 } else { 3 });
                } else if let Some((p, _)) = self.pane_at(col, row) {
                    self.focus(p);
                    self.step_plane(p, if up { 1 } else { -1 });
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if in_panel {
                    // a click on a tab switches to it; anywhere in the panel focuses it
                    let (tab, dot) = {
                        let h = self.hits.borrow();
                        let pos = (col, row).into();
                        (
                            h.panel_tabs.iter().find(|(_, r)| r.contains(pos)).map(|t| t.0),
                            h.layer_dots.iter().find(|(_, r)| r.contains(pos)).map(|d| d.0),
                        )
                    };
                    if let Some(t) = tab {
                        self.meta = Some(t);
                    } else if let Some(sel) = dot {
                        // the dot: select that row and show / hide it
                        self.sel = sel;
                        self.toggle_selected();
                    } else if self.meta == Some(Meta::Layers) {
                        let hit = self.hits.borrow().layer_rows.iter().find(|(_, y)| *y == row).map(|r| r.0);
                        if let Some(sel) = hit {
                            // select it; a drag from here moves it through the stack
                            self.sel = sel;
                            self.drag = Some(Drag::Layer);
                        }
                    }
                    self.meta_focus = true;
                    self.set_win_focus(false);
                } else if let Some(sel) = self.strip_label_at(col, row) {
                    // a layer strip label: select that image (the display keys act on it)
                    self.sel = sel;
                } else if let Some((sel, p, g)) = self.strip_at(col, row) {
                    // a layer thumbnail: the first click selects that image (the display keys act on it) and focuses
                    // its plane's pane, leaving the cursor; once both are current, clicks and drags move the cursor
                    // as in the pane (no double-click zoom: that is the panes')
                    if self.sel == sel && self.active == p && !self.meta_focus {
                        self.point(p, g, col, row);
                        self.drag = Some(Drag::Thumb(sel, p));
                    } else {
                        self.sel = sel;
                        self.focus(p);
                    }
                } else if let Some((p, g)) = self.pane_at(col, row) {
                    self.focus(p);
                    if let Some(g) = g {
                        self.point(p, g, col, row);
                        self.drag = Some(Drag::Cursor(p));
                    }
                    // a double-click opens the zoom view on this pane
                    if double {
                        self.drag = None;
                        self.go(View::Zoom);
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some(Drag::Cursor(p)) => {
                    if let Some(g) = self.geom_of(p) {
                        self.point(p, g, col, row);
                    }
                }
                Some(Drag::Thumb(sel, p)) => {
                    if let Some(g) = self.thumb_geom(sel, p) {
                        self.point(p, g, col, row);
                    }
                }
                _ => {}
            },
            MouseEventKind::Down(MouseButton::Right) if !in_panel && self.pane_at(col, row).is_some() => {
                if let Some(start) = self.sel_window() {
                    self.drag = Some(Drag::Window { col, row, start });
                }
            }
            MouseEventKind::Drag(MouseButton::Right) => {
                if let Some(Drag::Window { col: c0, row: r0, start }) = self.drag {
                    // right/left: wider/narrower window (less/more contrast); up/down: brighter/darker
                    let dx = col as f32 - c0 as f32;
                    let dy = row as f32 - r0 as f32;
                    let w = start.width() * (dx * 0.03).exp();
                    self.set_window(start.center() + dy * 0.02 * start.width(), w);
                }
            }
            MouseEventKind::Up(_) => self.drag = None,
            _ => {}
        }
    }
}

/// How long the terminal size must stay unchanged before voxbox draws again after a resize.
pub const RESIZE_QUIET: std::time::Duration = std::time::Duration::from_millis(150);

/// Debounces terminal resizes.
///
/// While a window is being dragged the size changes many times a second, and a frame laid out for one size can
/// reach the terminal after it has already shrunk. An image that then runs past the bottom makes the terminal scroll,
/// which moves everything ratatui has drawn without ratatui knowing, and the damage would stay on screen. So voxbox
/// doesn't draw while resizes keep coming, and does one full (clear + redraw) frame once the size has been stable
/// for [`RESIZE_QUIET`].
#[derive(Debug, Default)]
pub struct Settle {
    deadline: Option<web_time::Instant>,
}

impl Settle {
    /// A resize happened at `now`.
    pub fn resized(&mut self, now: web_time::Instant) {
        self.deadline = Some(now + RESIZE_QUIET);
    }

    /// Still settling: don't draw yet.
    pub fn pending(&self) -> bool {
        self.deadline.is_some()
    }

    /// How long until the settled redraw is due (None: nothing pending).
    pub fn wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// True exactly once, when the quiet period has passed: time for a full redraw.
    pub fn settled(&mut self, now: web_time::Instant) -> bool {
        if self.deadline.is_some_and(|d| now >= d) {
            self.deadline = None;
            true
        } else {
            false
        }
    }
}

/// Every word of `q`, ignoring case, appears in `s`.
fn words_match(q: &str, s: &str) -> bool {
    let s = s.to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| s.contains(w))
}

/// A query the browser takes as a path rather than a filter: it has a `/` or a glob, or starts with `~`.
fn looks_like_path(q: &str) -> bool {
    q.contains('/') || q.starts_with('~') || crate::files::is_glob(q)
}

/// Files the browser lists for this purpose (directories are always listed).
fn wanted_file(purpose: Purpose, p: &Path) -> bool {
    match purpose {
        Purpose::Lut(_) => crate::files::is_table(p),
        _ => crate::files::is_image(p),
    }
}

/// `p` made absolute (against the working directory) with `.` and `..` resolved by name, as a shell's `cd` does.
pub fn absolute(p: &Path) -> PathBuf {
    normalize(&std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()))
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            c => out.push(c),
        }
    }
    out
}
