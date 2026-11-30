//! Application state, keys and mouse. Drawing lives in `ui`; loading in `load`.

use std::cell::RefCell;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::load::{Loading, Msg};
use crate::render::Plane;
use crate::render::cmap::{ColorMode, Colormap, Window};
use crate::render::gfx::Gfx;
use crate::vol::Volume;

/// What the metadata panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meta {
    Header,
    Sidecar,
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
    /// Slice voxel under cell (col, row), clamped to the slice (so clicks just outside the image hit its edge).
    pub fn voxel(&self, col: u16, row: u16) -> (usize, usize) {
        let fx = ((col as f64 + 0.5 - self.x0) / self.w).clamp(0.0, 0.999_999);
        let fy = ((row as f64 + 0.5 - self.y0) / self.h).clamp(0.0, 0.999_999);
        ((fx * self.sw as f64) as usize, (fy * self.sh as f64) as usize)
    }
}

/// Screen regions from the last frame, for the mouse.
#[derive(Debug, Clone, Default)]
pub struct Hits {
    /// Each pane's whole rectangle (border included) and its image geometry.
    pub panes: Vec<(Plane, Rect, Option<ImageGeom>)>,
    pub panel: Option<Rect>,
    /// Largest useful scroll offset of the panel's current content.
    pub panel_max: usize,
}

/// A mouse drag in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// Left button: move the cursor within this pane.
    Cursor(Plane),
    /// Right button: window/level, from where the drag started.
    Window { col: u16, row: u16, start: Window },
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
    pub maximized: Option<Plane>,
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
    /// Interpolate when enlarging (graphics mode); `s` toggles.
    pub smooth: bool,
    /// Ask the main loop for a full terminal redraw (images must be re-sent after overlays or mode switches).
    pub clear: bool,
    /// Metadata panel (header or sidecar), if open.
    pub meta: Option<Meta>,
    /// Keys go to the metadata panel (scrolling) rather than the panes.
    pub meta_focus: bool,
    /// Scroll offset per panel tab (lines); clamped when drawn.
    pub meta_scroll: [usize; 2],
    /// Screen regions from the last frame (set while drawing).
    pub hits: RefCell<Hits>,
    drag: Option<Drag>,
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
            maximized: None,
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
            smooth: true,
            clear: false,
            meta: None,
            meta_focus: false,
            meta_scroll: [0; 2],
            hits: RefCell::new(Hits::default()),
            drag: None,
        }
    }

    /// Show a loaded volume: cursor at the centre, first volume, automatic window.
    pub fn set_volume(&mut self, v: Box<Volume>) {
        self.cursor = v.canon.dims.map(|d| d / 2);
        self.t = 0;
        self.window = Window { lo: v.range.0, hi: v.range.1 };
        self.vol = Some(v);
        self.loading = None;
        self.error = None;
    }

    pub fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Loaded(v) => self.set_volume(v),
            Msg::Failed(e) => {
                self.loading = None;
                self.error = Some(e);
            }
        }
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

    /// Planes drawn right now, in display order.
    pub fn shown(&self) -> Vec<Plane> {
        match self.maximized {
            Some(p) => vec![p],
            None => Plane::ALL.into_iter().filter(|p| self.visible[p.index()]).collect(),
        }
    }

    fn focus(&mut self, p: Plane) {
        self.visible[p.index()] = true;
        self.active = p;
        self.meta_focus = false;
        if self.maximized.is_some() {
            self.maximized = Some(p);
        }
    }

    /// Next (or previous) focus: the shown planes, then the metadata panel if it is open.
    fn cycle(&mut self, back: bool) {
        let planes: Vec<Plane> = if self.maximized.is_some() {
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
        self.maximized = None;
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

    /// Smallest window width worth allowing (relative to the data range).
    fn min_width(&self) -> f32 {
        self.vol.as_ref().map_or(1e-6, |v| ((v.minmax.1 - v.minmax.0).abs() * 1e-5).max(1e-6))
    }

    fn set_window(&mut self, center: f32, width: f32) {
        let w = width.max(self.min_width());
        self.window = Window { lo: center - w / 2.0, hi: center + w / 2.0 };
    }

    /// Scale the window width around its centre (`f` < 1: more contrast).
    fn contrast(&mut self, f: f32) {
        let (c, w) = (self.window.center(), self.window.width());
        self.set_window(c, w * f);
    }

    /// Shift the window centre by a fraction of its width (negative: brighter).
    fn level(&mut self, frac: f32) {
        let (c, w) = (self.window.center(), self.window.width());
        self.set_window(c + frac * w, w);
    }

    fn reset_window(&mut self) {
        if let Some(v) = &self.vol {
            self.window = Window { lo: v.range.0, hi: v.range.1 };
        }
    }

    pub fn handle_key(&mut self, k: KeyEvent) {
        if k.modifiers.contains(KeyModifiers::CONTROL) && matches!(k.code, KeyCode::Char('c')) {
            self.quit = true;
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
        if self.meta_focus && self.meta.is_some() {
            let handled = match k.code {
                KeyCode::Up | KeyCode::Char('k') => Some(-1),
                KeyCode::Down | KeyCode::Char('j') => Some(1),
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
        match k.code {
            KeyCode::Esc if self.meta.is_some() => {
                self.meta = None;
                self.meta_focus = false;
            }
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.show_help = true,
            KeyCode::Tab => self.cycle(false),
            KeyCode::BackTab => self.cycle(true),
            KeyCode::Char('1') => self.focus(Plane::Axial),
            KeyCode::Char('2') => self.focus(Plane::Coronal),
            KeyCode::Char('3') => self.focus(Plane::Sagittal),
            KeyCode::Up | KeyCode::Char('k') => self.step_slice(1),
            KeyCode::Down | KeyCode::Char('j') => self.step_slice(-1),
            KeyCode::PageUp => self.step_slice(10),
            KeyCode::PageDown => self.step_slice(-10),
            KeyCode::Home => self.step_slice(isize::MIN / 2),
            KeyCode::End => self.step_slice(isize::MAX / 2),
            KeyCode::Right | KeyCode::Char('l') => self.step_volume(1),
            KeyCode::Left | KeyCode::Char('h') => self.step_volume(-1),
            KeyCode::Char(']') => self.step_volume(10),
            KeyCode::Char('[') => self.step_volume(-10),
            KeyCode::Char('x') => self.hide_active(),
            KeyCode::Char('X') => {
                self.visible = [true; 3];
                self.maximized = None;
            }
            KeyCode::Char('z') | KeyCode::Enter => {
                self.maximized = if self.maximized.is_some() { None } else { Some(self.active) };
            }
            KeyCode::Char('+') => self.crosshair = !self.crosshair,
            KeyCode::Char('g') if self.gfx.is_some() => {
                self.use_gfx = !self.use_gfx;
                self.clear = true;
            }
            KeyCode::Char('s') => self.smooth = !self.smooth,
            KeyCode::Char('i') => self.toggle_meta(Meta::Header),
            KeyCode::Char('J') => self.toggle_meta(Meta::Sidecar),
            KeyCode::Char('c') => self.cmap = self.cmap.next(),
            KeyCode::Char('C') => self.cmap = self.cmap.prev(),
            KeyCode::Char('w') => self.contrast(0.85),
            KeyCode::Char('W') => self.contrast(1.0 / 0.85),
            KeyCode::Char('b') => self.level(-0.05),
            KeyCode::Char('B') => self.level(0.05),
            KeyCode::Char('r') => self.reset_window(),
            KeyCode::Char('R') => self.radiological = !self.radiological,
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

    pub fn handle_mouse(&mut self, m: MouseEvent) {
        if self.show_help {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.show_help = false;
                self.clear = self.graphics().is_some();
            }
            return;
        }
        let (col, row) = (m.column, m.row);
        let in_panel = self.hits.borrow().panel.is_some_and(|r| r.contains((col, row).into()));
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
                self.drag = Some(Drag::Window { col, row, start: self.window });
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
