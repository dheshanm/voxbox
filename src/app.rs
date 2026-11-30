//! Application state and key handling. Drawing lives in `ui`; loading in `load`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::load::{Loading, Msg};
use crate::render::Plane;
use crate::render::cmap::{ColorMode, Window};
use crate::render::gfx::Gfx;
use crate::vol::Volume;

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
            mode,
            cell_aspect,
            show_help: false,
            quit: false,
            gfx: None,
            use_gfx: false,
            gfx_note: None,
            smooth: true,
            clear: false,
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
        if self.maximized.is_some() {
            self.maximized = Some(p);
        }
    }

    /// Next (or previous) visible plane after the active one.
    fn cycle(&mut self, back: bool) {
        let all = Plane::ALL;
        let cands: Vec<Plane> = if self.maximized.is_some() {
            all.to_vec()
        } else {
            all.into_iter().filter(|p| self.visible[p.index()]).collect()
        };
        if cands.is_empty() {
            return;
        }
        let pos = cands.iter().position(|&p| p == self.active).unwrap_or(0);
        let n = cands.len();
        let next = if back { cands[(pos + n - 1) % n] } else { cands[(pos + 1) % n] };
        self.focus(next);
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

    /// Move the cursor along the active plane's normal.
    fn step_slice(&mut self, d: isize) {
        let Some(v) = &self.vol else { return };
        let a = self.active.normal();
        let n = v.canon.dims[a] as isize;
        self.cursor[a] = (self.cursor[a] as isize + d).clamp(0, n - 1) as usize;
    }

    fn step_volume(&mut self, d: isize) {
        let Some(v) = &self.vol else { return };
        self.t = (self.t as isize + d).clamp(0, v.nt as isize - 1) as usize;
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
        match k.code {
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
            _ => {}
        }
    }
}
