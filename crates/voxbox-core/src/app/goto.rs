//! Go to a voxel (`:`) and jump mode (`'`).

use super::*;

/// The go-to prompt and jump mode.
pub struct Modes {
    /// The go-to prompt, if open.
    pub goto: Option<Goto>,
    /// Jump mode, if on.
    pub jump: Option<Jump>,
    /// How long jump mode waits for the next label after a pick.
    pub jump_timeout: std::time::Duration,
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

impl App {
    /// The number of volumes a typed T indexes: the selected layer's when it is 4D, else the base's (as ←→ step).
    pub fn goto_nt(&self) -> usize {
        match self.sel_4d_layer().and_then(|i| self.stack.layers.get(i)) {
            Some(l) => l.vol.nt,
            None => self.vol.as_ref().map_or(1, |v| v.nt),
        }
    }

    pub(super) fn goto_key(&mut self, k: KeyEvent) {
        let Some(g) = self.modes.goto.as_mut() else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc => self.modes.goto = None,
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
        let Some(g) = self.modes.goto.as_mut() else { return };
        if g.query.trim().is_empty() {
            self.modes.goto = None;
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
            if let Some(g) = self.modes.goto.as_mut() {
                g.note = Some("this image has one volume: give i j k only".into());
            }
            return;
        }
        let Some(v) = &self.vol else { return };
        self.nav.cursor = v.canon.from_voxel(ijk);
        if let Some(t) = t.map(|t| t.min(nt - 1)) {
            self.playback.run = None;
            self.pick_volume(t);
        }
        if let Some(p) = self.layout.zoom {
            self.center_on_cursor(p);
        }
        self.modes.goto = None;
    }

    /// `'`: jump mode on the active view (the zoomed one in the zoom view), its grid over the part of the slice in
    /// view. That part comes from the zoom as it is now, not as it was last drawn: a zoom or pan key handled in the
    /// same batch as `'` has not been drawn yet.
    pub(super) fn start_jump(&mut self) {
        let Some(v) = &self.vol else { return };
        let p = self.layout.zoom.unwrap_or(self.nav.active);
        let (ax, ay) = p.axes();
        let (w, h) = (v.canon.dims[ax], v.canon.dims[ay]);
        let whole = Region { x0: 0.0, x1: w as f64, y0: 0.0, y1: h as f64 };
        let region = match self.layout.zoom {
            Some(_) => {
                let z = self.layout.zooms[p.index()].factor;
                self.main_view(p).map_or(whole, |m| m.frame.region(z, self.zoom_center(p)))
            }
            None => whole,
        };
        self.panels.meta_focus = false;
        self.modes.jump = Some(Jump {
            plane: p,
            grid: JumpGrid::new(region, w, h),
            history: Vec::new(),
            origin: self.nav.cursor,
            deadline: None,
        });
    }

    /// A key in jump mode: a label picks its intersection, Backspace takes the last pick back, Enter (or `'` again)
    /// keeps the cursor where it is, Esc puts it back where it was. Other keys do nothing, and neither do labels
    /// with Ctrl or Alt held.
    pub(super) fn jump_key(&mut self, k: KeyEvent, now: web_time::Instant) {
        let Some(j) = self.modes.jump.as_mut() else { return };
        let Some(v) = &self.vol else {
            self.end_jump();
            return;
        };
        let end = match k.code {
            KeyCode::Esc => {
                self.nav.cursor = j.origin;
                true
            }
            KeyCode::Enter | KeyCode::Char('\'') => true,
            KeyCode::Backspace => {
                if let Some((g, c)) = j.history.pop() {
                    j.grid = g;
                    self.nav.cursor = c;
                    j.deadline = (!j.history.is_empty()).then(|| now + self.modes.jump_timeout);
                }
                false
            }
            KeyCode::Char(c) if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
                let Some((pt, next)) = j.grid.pick(c) else { return };
                let (x, y) = j.grid.voxel(pt);
                j.history.push((j.grid, self.nav.cursor));
                j.grid = next;
                j.deadline = Some(now + self.modes.jump_timeout);
                self.nav.cursor = j.plane.from_xy(v.canon.dims, self.nav.cursor, x, y, self.display.radiological);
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
    pub(super) fn end_jump(&mut self) {
        if self.modes.jump.take().is_some() && self.pointer.hits.borrow().jump_mag.is_some() {
            self.req.clear |= self.graphics().is_some();
        }
    }

    /// How long until jump mode ends by itself, if it will.
    pub fn jump_wait(&self, now: web_time::Instant) -> Option<std::time::Duration> {
        self.modes.jump.as_ref()?.deadline.map(|d| d.saturating_duration_since(now))
    }
}
