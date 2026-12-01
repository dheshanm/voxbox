//! Application state, keys and mouse. Drawing lives in `ui`; loading in `load`.

use std::cell::RefCell;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::load::{Loading, Msg};
use crate::render::Plane;
use crate::render::cmap::{ColorMode, Colormap, Window};
use crate::render::gfx::Gfx;
use crate::render::layer::{Kind, Layer, LayerSpec, Layers, Style};
use crate::render::view::{Frame, Region};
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

/// Screen regions from the last frame, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct Hits {
    /// Zoom view: the big view and the overview thumbnail.
    pub zoom_main: Option<ViewHit>,
    pub zoom_thumb: Option<ViewHit>,
    /// Each pane's whole rectangle (border included) and its image geometry.
    pub panes: Vec<(Plane, Rect, Option<ImageGeom>)>,
    pub panel: Option<Rect>,
    /// The panel's clickable tabs (on its top border).
    pub panel_tabs: Vec<(Meta, Rect)>,
    /// Largest useful scroll offset of the panel's current content.
    pub panel_max: usize,
    /// The time-series plot, if drawn.
    pub ts: Option<TsHit>,
    /// Rows of the layers panel: (layer selection, screen row).
    pub layer_rows: Vec<(usize, u16)>,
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
    /// Left button on the time-series plot: the volume follows the pointer.
    Volume,
}

/// The file picker (`o`): filter the files to choose one, or type a path, directory or glob for a new list.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    pub query: String,
    /// Selected row of `App::picker_matches`.
    pub sel: usize,
    /// The outcome of the last path / glob (`true`: an error), shown under the input.
    pub note: Option<(String, bool)>,
    pub purpose: Purpose,
    /// `AddLayer`: the files a typed directory or glob found (None: the session's files). The session's own list
    /// is never changed from here.
    pub list: Option<Vec<PathBuf>>,
}

/// What the picker's choice is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    /// Show this file (`o`).
    #[default]
    Open,
    /// Add it as a layer over the current image (`a` in the layers panel).
    AddLayer,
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
    pub crosshair: bool,
    pub radiological: bool,
    pub window: Window,
    pub cmap: Colormap,
    pub mode: ColorMode,
    pub cell_aspect: f64,
    pub show_help: bool,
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
    /// A path, directory or glob typed in the picker, for the main loop to expand (`files::expand`), which then
    /// calls `on_expanded`.
    pub expand: Option<String>,
    /// Time-series plot under the image for 4D files (`t` toggles).
    pub show_ts: bool,
    drag: Option<Drag>,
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
}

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
            crosshair: true,
            radiological: false,
            window: Window { lo: 0.0, hi: 1.0 },
            cmap: Colormap::Gray,
            mode,
            cell_aspect,
            show_help: false,
            quit: false,
            gfx: None,
            use_gfx: false,
            gfx_note: None,
            smooth: false,
            clear: false,
            meta: None,
            meta_focus: false,
            meta_scroll: [0; 3],
            hits: RefCell::new(Hits::default()),
            start: Startup::default(),
            files: Vec::new(),
            file_idx: 0,
            want: None,
            load_id: 0,
            carry: None,
            picker: None,
            expand: None,
            show_ts: true,
            drag: None,
            layers: Layers::default(),
            sel: 0,
            want_layers: Vec::new(),
            layer_loads: Vec::new(),
            next_layer_id: 0,
            layer_error: None,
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
    }

    /// A load finished. Results of superseded loads, or of a load the user has already moved past (another file is
    /// waiting in `want`), are dropped.
    pub fn on_msg(&mut self, m: Msg) {
        // layers first: their ids are separate, and they must not touch the base file's load state
        let id = match m {
            Msg::LayerLoaded(id, v) => return self.on_layer(id, Ok(v)),
            Msg::LayerFailed(id, e) => return self.on_layer(id, Err(e)),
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
            Msg::LayerLoaded(..) | Msg::LayerFailed(..) => {}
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

    pub fn layer_started(&mut self, id: u64, l: Loading) {
        if let Some(ll) = self.layer_loads.iter_mut().find(|ll| ll.id == id) {
            ll.loading = Some(l);
        }
    }

    fn on_layer(&mut self, id: u64, r: Result<Box<Volume>, String>) {
        let Some(i) = self.layer_loads.iter().position(|ll| ll.id == id) else { return };
        let ll = self.layer_loads.remove(i);
        match r.and_then(|v| ll.spec.build(v)) {
            Ok(layer) => {
                self.layers.push(layer);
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
            KeyCode::Char('a') => self.open_picker(Purpose::AddLayer),
            KeyCode::Char('d') | KeyCode::Delete => {
                // the base can't be removed (it is the image being viewed)
                if let Some(i) = overlay {
                    self.layers.remove(i);
                    self.sel = self.layers.sel_at(row.min(self.layers.rows() - 1));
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
        let from = self.want.unwrap_or(self.file_idx);
        let to = (from as isize + d).clamp(0, self.files.len() as isize - 1) as usize;
        if to != from {
            // back to the file being shown (or still loading): nothing to do
            self.want = (to != self.file_idx).then_some(to);
        }
    }

    /// Indices of the files that match the picker's query: every word, ignoring case, appears in the path.
    pub fn picker_matches(&self) -> Vec<usize> {
        let q = self.picker.as_ref().map(|p| p.query.to_lowercase()).unwrap_or_default();
        let words: Vec<&str> = q.split_whitespace().collect();
        let files = self.picker_files();
        (0..files.len())
            .filter(|&i| {
                let path = files[i].to_string_lossy().to_lowercase();
                words.iter().all(|w| path.contains(w))
            })
            .collect()
    }

    /// The files the picker lists: its own (adding a layer from a typed directory / glob) or the session's.
    pub fn picker_files(&self) -> &[PathBuf] {
        self.picker.as_ref().and_then(|p| p.list.as_deref()).unwrap_or(&self.files)
    }

    fn open_picker(&mut self, purpose: Purpose) {
        let sel = if purpose == Purpose::Open { self.file_idx } else { 0 };
        self.picker = Some(Picker { sel, purpose, ..Picker::default() });
    }

    fn close_picker(&mut self) {
        self.picker = None;
        // images under the dialog must be sent again
        self.clear = self.graphics().is_some();
    }

    fn picker_key(&mut self, k: KeyEvent) {
        let n = self.picker_matches().len();
        let Some(p) = self.picker.as_mut() else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let step = |sel: usize, d: isize| (sel as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize;
        match k.code {
            KeyCode::Esc => self.close_picker(),
            KeyCode::Enter => self.picker_submit(),
            KeyCode::Up => p.sel = step(p.sel, -1),
            KeyCode::Down | KeyCode::Tab => p.sel = step(p.sel, 1),
            KeyCode::BackTab => p.sel = step(p.sel, -1),
            KeyCode::PageUp => p.sel = step(p.sel, -10),
            KeyCode::PageDown => p.sel = step(p.sel, 10),
            KeyCode::Home => p.sel = 0,
            KeyCode::End => p.sel = n.saturating_sub(1),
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

    /// Enter: open the selected file; or, for a glob or a query no file matches, ask for that path to be expanded.
    /// Adding a layer, a typed file is added as it is.
    fn picker_submit(&mut self) {
        let matches = self.picker_matches();
        let Some(p) = &self.picker else { return };
        let q = p.query.trim();
        if p.purpose == Purpose::AddLayer {
            let path = PathBuf::from(q);
            let chosen = if !q.is_empty() && path.is_file() {
                Some(path)
            } else if !q.is_empty() && (crate::files::is_glob(q) || matches.is_empty()) {
                self.expand = Some(q.to_string());
                return;
            } else {
                matches.get(p.sel).map(|&i| self.picker_files()[i].clone())
            };
            if let Some(path) = chosen {
                self.add_layer(LayerSpec::new(path, Kind::Auto), true);
                self.close_picker();
            }
            return;
        }
        if !q.is_empty() && (crate::files::is_glob(q) || matches.is_empty()) {
            self.expand = Some(q.to_string());
            return;
        }
        if let Some(&i) = matches.get(p.sel) {
            self.want = (i != self.file_idx).then_some(i);
            self.close_picker();
        }
    }

    /// The files a path / directory / glob from the picker expanded to: they replace the list. The file shown stays
    /// if it is among them; otherwise the first one opens. The picker stays open to choose from the new list.
    pub fn on_expanded(&mut self, r: Result<Vec<PathBuf>, String>) {
        let Some(p) = self.picker.as_mut() else { return };
        if p.purpose == Purpose::AddLayer {
            // the picker's own list: the session's files are left alone
            match r {
                Err(e) => p.note = Some((e, true)),
                Ok(list) => {
                    let n = list.len();
                    p.note = Some((format!("{n} file{}", if n == 1 { "" } else { "s" }), false));
                    p.query.clear();
                    p.sel = 0;
                    p.list = Some(list);
                }
            }
            return;
        }
        match r {
            Err(e) => p.note = Some((e, true)),
            Ok(list) => {
                let n = list.len();
                let more = if n >= crate::files::MAX_FILES { " (stopped there)" } else { "" };
                p.note = Some((format!("{n} file{}{more}", if n == 1 { "" } else { "s" }), false));
                p.query.clear();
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
                if let Some(p) = self.picker.as_mut() {
                    p.sel = self.file_idx;
                }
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

    /// Whether the time-series plot goes under an image area of this size.
    pub fn ts_shown(&self, v: &Volume, area: Rect) -> bool {
        self.show_ts && v.nt > 1 && area.height >= TS_MIN_AREA
    }

    /// Planes drawn right now, in display order.
    pub fn shown(&self) -> Vec<Plane> {
        match self.zoom {
            Some(p) => vec![p],
            None => Plane::ALL.into_iter().filter(|p| self.visible[p.index()]).collect(),
        }
    }

    fn focus(&mut self, p: Plane) {
        self.visible[p.index()] = true;
        self.active = p;
        self.meta_focus = false;
        if self.zoom.is_some() {
            self.zoom = Some(p);
        }
    }

    /// Next (or previous) focus: the shown planes, then the metadata panel if it is open.
    fn cycle(&mut self, back: bool) {
        let planes: Vec<Plane> = if self.zoom.is_some() {
            Plane::ALL.to_vec()
        } else {
            Plane::ALL.into_iter().filter(|p| self.visible[p.index()]).collect()
        };
        // positions: planes..., then None for the panel
        let mut slots: Vec<Option<Plane>> = planes.into_iter().map(Some).collect();
        if self.meta.is_some() {
            slots.push(None);
        }
        let n = slots.len();
        if n == 0 {
            return;
        }
        let cur = if self.meta_focus { slots.iter().position(Option::is_none) } else { None }
            .or_else(|| slots.iter().position(|s| *s == Some(self.active)))
            .unwrap_or(0);
        match slots[if back { (cur + n - 1) % n } else { (cur + 1) % n }] {
            Some(p) => self.focus(p),
            None => self.meta_focus = true,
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

    fn step_slice(&mut self, d: isize) {
        self.step_plane(self.active, d);
    }

    fn step_volume(&mut self, d: isize) {
        let Some(v) = &self.vol else { return };
        self.t = (self.t as isize + d).clamp(0, v.nt as isize - 1) as usize;
    }

    /// Open the panel on `m`, or close it if it already shows `m`.
    fn toggle_meta(&mut self, m: Meta) {
        if self.meta == Some(m) {
            self.meta = None;
            self.meta_focus = false;
        } else {
            self.meta = Some(m);
            self.meta_focus = true;
        }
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
    fn toggle_zoom(&mut self) {
        self.zoom = if self.zoom.is_some() { None } else { Some(self.active) };
    }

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
        if self.picker.is_some() {
            self.picker_key(k);
            return;
        }
        if self.show_help {
            // any key closes help; q still quits. Images under the overlay must be sent again.
            self.show_help = false;
            self.clear = self.graphics().is_some();
            if matches!(k.code, KeyCode::Char('q')) {
                self.quit = true;
            }
            return;
        }
        if self.meta_focus && self.meta == Some(Meta::Layers) && self.layers_key(k) {
            return;
        }
        if self.meta_focus && self.meta.is_some() {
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
            KeyCode::Esc if self.meta.is_some() => {
                self.meta = None;
                self.meta_focus = false;
            }
            KeyCode::Esc if self.zoom.is_some() => self.zoom = None,
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Char('o') => self.open_picker(Purpose::Open),
            KeyCode::Char('n') => self.step_file(1),
            KeyCode::Char('p') => self.step_file(-1),
            KeyCode::Tab => self.cycle(false),
            KeyCode::BackTab => self.cycle(true),
            KeyCode::Char('1') => self.focus(Plane::Axial),
            KeyCode::Char('2') => self.focus(Plane::Coronal),
            KeyCode::Char('3') => self.focus(Plane::Sagittal),
            KeyCode::Up => self.step_slice(1),
            KeyCode::Down => self.step_slice(-1),
            KeyCode::PageUp => self.step_slice(10),
            KeyCode::PageDown => self.step_slice(-10),
            KeyCode::Home => self.step_slice(isize::MIN / 2),
            KeyCode::End => self.step_slice(isize::MAX / 2),
            KeyCode::Right | KeyCode::Char('l') => self.step_volume(1),
            KeyCode::Left | KeyCode::Char('h') => self.step_volume(-1),
            KeyCode::Char(']') => self.step_volume(10),
            KeyCode::Char('[') => self.step_volume(-10),
            KeyCode::Char('x') if self.zoom.is_none() => self.hide_active(),
            KeyCode::Char('X') => {
                self.visible = [true; 3];
                self.zoom = None;
            }
            KeyCode::Char('z') | KeyCode::Enter => self.toggle_zoom(),
            KeyCode::Char('+') | KeyCode::Char('=') => {
                if self.zoom.is_none() {
                    // from the normal view: open zoom view on the active plane, zooming in on the cursor
                    self.zoom = Some(self.active);
                    if self.zooms[self.active.index()].factor <= 1.0
                        && let Some(c) = self.cursor_display(self.active)
                    {
                        self.set_zoom(self.active, 1.0, c);
                    }
                }
                self.zoom_by(self.active, 1.25, None);
            }
            KeyCode::Char('-') if self.zoom.is_some() => self.zoom_by(self.active, 0.8, None),
            KeyCode::Char('0') if self.zoom.is_some() => self.zooms[self.active.index()] = Zoom::default(),
            KeyCode::Char('f') if self.zoom.is_some() => self.center_on_cursor(self.active),
            KeyCode::Char('#') => self.crosshair = !self.crosshair,
            KeyCode::Char('g') if self.gfx.is_some() => {
                self.use_gfx = !self.use_gfx;
                self.clear = true;
            }
            KeyCode::Char('s') => self.smooth = !self.smooth,
            KeyCode::Char('i') => self.toggle_meta(Meta::Header),
            KeyCode::Char('j') => self.toggle_meta(Meta::Sidecar),
            KeyCode::Char('L') => self.toggle_meta(Meta::Layers),
            // the selected image (the base too); V: every layer over it
            KeyCode::Char('v') => self.toggle_selected(),
            KeyCode::Char('V') => self.toggle_visible(None),
            KeyCode::Char('c') => self.cycle_cmap(false),
            KeyCode::Char('C') => self.cycle_cmap(true),
            KeyCode::Char('w') => self.contrast(0.85),
            KeyCode::Char('W') => self.contrast(1.0 / 0.85),
            KeyCode::Char('b') => self.level(-0.05),
            KeyCode::Char('B') => self.level(0.05),
            KeyCode::Char('r') => self.reset_window(),
            KeyCode::Char('R') => self.radiological = !self.radiological,
            KeyCode::Char('t') if self.vol.as_ref().is_some_and(|v| v.nt > 1) => {
                self.show_ts = !self.show_ts;
                // the panes change size: images must be sent again
                self.clear = self.graphics().is_some();
            }
            _ => {}
        }
    }

    /// Pane (and its image geometry) under a cell.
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

    /// Mouse in the zoom view: wheel zooms at the pointer, drag pans, click moves the cursor; on the overview,
    /// click/drag moves the box and the wheel steps slices. Returns false for events it doesn't take (right-drag
    /// window/level, the panel) so the normal handling applies.
    fn zoom_mouse(&mut self, m: MouseEvent) -> bool {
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
                if let Some(v) = at(main) {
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

    /// Mouse on the time-series plot: click or drag picks the volume, the wheel steps it. Returns false for events
    /// it doesn't take.
    fn ts_mouse(&mut self, m: MouseEvent, at: Option<TsHit>) -> bool {
        let dragging = self.drag == Some(Drag::Volume);
        match (m.kind, at) {
            (MouseEventKind::ScrollUp, Some(_)) => self.step_volume(1),
            (MouseEventKind::ScrollDown, Some(_)) => self.step_volume(-1),
            (MouseEventKind::Down(MouseButton::Left), Some(h)) => {
                self.t = h.volume_at(m.column);
                self.drag = Some(Drag::Volume);
            }
            (MouseEventKind::Drag(MouseButton::Left), _) if dragging => {
                let last = self.hits.borrow().ts;
                if let Some(h) = last {
                    self.t = h.volume_at(m.column);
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

    pub fn handle_mouse(&mut self, m: MouseEvent) {
        if self.picker.is_some() {
            let d = match m.kind {
                MouseEventKind::ScrollUp => KeyCode::Up,
                MouseEventKind::ScrollDown => KeyCode::Down,
                _ => return,
            };
            self.picker_key(KeyEvent::new(d, KeyModifiers::NONE));
            return;
        }
        if self.show_help {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.show_help = false;
                self.clear = self.graphics().is_some();
            }
            return;
        }
        let (col, row) = (m.column, m.row);
        let in_panel = self.hits.borrow().panel.is_some_and(|r| r.contains((col, row).into()));
        let ts = self.hits.borrow().ts.filter(|h| h.panel.contains((col, row).into()));
        if !in_panel && ts.is_none() && self.drag != Some(Drag::Volume) && self.zoom.is_some() && self.zoom_mouse(m) {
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
                    let tab =
                        self.hits.borrow().panel_tabs.iter().find(|(_, r)| r.contains((col, row).into())).map(|t| t.0);
                    if let Some(t) = tab {
                        self.meta = Some(t);
                    } else if self.meta == Some(Meta::Layers) {
                        let hit = self.hits.borrow().layer_rows.iter().find(|(_, y)| *y == row).map(|r| r.0);
                        if let Some(sel) = hit {
                            self.sel = sel;
                        }
                    }
                    self.meta_focus = true;
                } else if let Some((p, g)) = self.pane_at(col, row) {
                    self.focus(p);
                    if let Some(g) = g {
                        self.point(p, g, col, row);
                        self.drag = Some(Drag::Cursor(p));
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(Drag::Cursor(p)) = self.drag
                    && let Some(g) = self.geom_of(p)
                {
                    self.point(p, g, col, row);
                }
            }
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
    deadline: Option<std::time::Instant>,
}

impl Settle {
    /// A resize happened at `now`.
    pub fn resized(&mut self, now: std::time::Instant) {
        self.deadline = Some(now + RESIZE_QUIET);
    }

    /// Still settling: don't draw yet.
    pub fn pending(&self) -> bool {
        self.deadline.is_some()
    }

    /// How long until the settled redraw is due (None: nothing pending).
    pub fn wait(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// True exactly once, when the quiet period has passed: time for a full redraw.
    pub fn settled(&mut self, now: std::time::Instant) -> bool {
        if self.deadline.is_some_and(|d| now >= d) {
            self.deadline = None;
            true
        } else {
            false
        }
    }
}
