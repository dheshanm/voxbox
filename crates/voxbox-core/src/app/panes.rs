//! The three panes: which are shown and focused, slice and cursor movement, volumes, and the metadata panel.

use super::*;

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

impl App {
    /// What the time-series plot, the gradients strip and the panes' gradient compass show: the image ←→ step (the
    /// selected layer when it is 4D, else the base), at the volume it shows. None without a base.
    pub fn series_src(&self) -> Option<Series<'_>> {
        let base = self.vol.as_deref()?;
        Some(match self.sel_4d_layer().and_then(|i| self.stack.layers.get(i).map(|l| (i, l))) {
            Some((i, l)) => Series {
                vol: &l.vol,
                t: l.volume_index(self.nav.t, base.nt),
                voxel: crate::render::layer::layer_voxel(base, &l.vol, self.nav.cursor),
                layer: Some(i),
            },
            None => Series { vol: base, t: self.nav.t, voxel: Some(self.nav.cursor), layer: None },
        })
    }

    /// Whether the time-series plot goes under an image area of this size (the plotted image is 4D).
    pub fn ts_shown(&self, area: Rect) -> bool {
        self.panels.show_ts && area.height >= TS_MIN_AREA && self.series_src().is_some_and(|s| s.vol.nt > 1)
    }

    /// Whether the gradients strip (diffusion files) goes under the time-series plot of an image area of this size.
    pub fn grad_shown(&self, area: Rect) -> bool {
        self.ts_shown(area)
            && area.height >= GRAD_MIN_AREA
            && self.series_src().is_some_and(|s| s.vol.gradients.is_some())
    }

    /// Planes drawn right now, in display order.
    pub fn shown(&self) -> Vec<Plane> {
        match self.layout.zoom {
            Some(p) => vec![p],
            None if self.layout.lightbox.is_some() => vec![self.nav.active],
            None => Plane::ALL.into_iter().filter(|p| self.nav.visible[p.index()]).collect(),
        }
    }

    pub(super) fn focus(&mut self, p: Plane) {
        self.nav.visible[p.index()] = true;
        self.nav.active = p;
        self.panels.meta_focus = false;
        self.set_win_focus(false);
        if self.layout.zoom.is_some() {
            self.layout.zoom = Some(p);
        }
    }

    /// Next (or previous) focus: the shown planes, then the metadata panel if it is open, then the window box
    /// under the layers panel if it is drawn.
    pub(super) fn cycle(&mut self, back: bool) {
        #[derive(Clone, Copy, PartialEq)]
        enum Slot {
            Pane(Plane),
            Panel,
            Win,
        }
        let planes: Vec<Plane> = if self.layout.zoom.is_some() || self.layout.lightbox.is_some() {
            Plane::ALL.to_vec()
        } else {
            Plane::ALL.into_iter().filter(|p| self.nav.visible[p.index()]).collect()
        };
        let mut slots: Vec<Slot> = planes.into_iter().map(Slot::Pane).collect();
        if self.panels.meta.is_some() {
            slots.push(Slot::Panel);
            if self.panels.meta == Some(Meta::Layers) && self.pointer.hits.borrow().win.is_some() {
                slots.push(Slot::Win);
            }
        }
        let n = slots.len();
        if n == 0 {
            return;
        }
        let now = if self.win_focused() {
            Slot::Win
        } else if self.panels.meta_focus {
            Slot::Panel
        } else {
            Slot::Pane(self.nav.active)
        };
        let cur = slots.iter().position(|s| *s == now).unwrap_or(0);
        match slots[if back { (cur + n - 1) % n } else { (cur + 1) % n }] {
            Slot::Pane(p) => self.focus(p),
            Slot::Panel => {
                self.panels.meta_focus = true;
                self.set_win_focus(false);
            }
            Slot::Win => self.set_win_focus(true),
        }
    }

    pub(super) fn hide_active(&mut self) {
        let shown = Plane::ALL.iter().filter(|p| self.nav.visible[p.index()]).count();
        if shown <= 1 {
            return;
        }
        self.nav.visible[self.nav.active.index()] = false;
        let i = self.nav.active.index();
        self.nav.active =
            (1..3).map(|d| Plane::ALL[(i + d) % 3]).find(|q| self.nav.visible[q.index()]).unwrap_or(self.nav.active);
    }

    /// Move the cursor along a plane's normal.
    pub(super) fn step_plane(&mut self, p: Plane, d: isize) {
        let Some(v) = &self.vol else { return };
        let a = p.normal();
        let n = v.canon.dims[a] as isize;
        self.nav.cursor[a] = (self.nav.cursor[a] as isize + d).clamp(0, n - 1) as usize;
    }

    /// Step the active plane's slice; in the lightbox, step from tile to tile.
    pub(super) fn step_slice(&mut self, d: isize) {
        if self.layout.lightbox.is_some() {
            self.lb_step(d);
        } else {
            self.step_plane(self.nav.active, d);
        }
    }

    /// Move the cursor within the active pane by (dx, dy) voxels in screen directions (x right, y down), so it
    /// follows the image however it is drawn (radiological mirrors x). The slice and volume stay put. In the zoom
    /// view, the view pans just enough to keep the crosshair on screen.
    pub(super) fn move_cursor(&mut self, dx: isize, dy: isize) {
        // the lightbox: through its grid, a tile at a time
        if self.layout.lightbox.is_some() {
            let cols = self.pointer.hits.borrow().lb_cols.max(1) as isize;
            self.lb_step(dx + dy * cols);
            return;
        }
        let p = self.nav.active;
        let Some(v) = &self.vol else { return };
        let dims = v.canon.dims;
        let (ax, ay) = p.axes();
        let (x, y) = p.cursor_xy(dims, self.nav.cursor, self.display.radiological);
        let x = (x as isize + dx).clamp(0, dims[ax] as isize - 1) as usize;
        let y = (y as isize + dy).clamp(0, dims[ay] as isize - 1) as usize;
        self.nav.cursor = p.from_xy(dims, self.nav.cursor, x, y, self.display.radiological);
        if self.layout.zoom == Some(p)
            && let (Some(view), Some((cx, cy))) = (self.main_view(p), self.cursor_display(p))
        {
            let z = self.layout.zooms[p.index()].factor;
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
    pub(super) fn step_volume(&mut self, d: isize) {
        // a volume picked by hand stops playback there
        self.playback.run = None;
        let base_nt = self.vol.as_ref().map_or(1, |v| v.nt);
        let t = self.nav.t;
        if let Some(i) = self.sel_4d_layer()
            && let Some(l) = self.stack.layers.get_mut(i)
        {
            let shown = l.volume_index(t, base_nt);
            l.t = LayerT::Fixed((shown as isize + d).clamp(0, l.vol.nt as isize - 1) as usize);
            return;
        }
        self.step_base_volume(d);
    }

    fn step_base_volume(&mut self, d: isize) {
        let Some(v) = &self.vol else { return };
        self.nav.t = (self.nav.t as isize + d).clamp(0, v.nt as isize - 1) as usize;
    }

    /// Show volume `t` of what ←→ step: the selected 4D layer (pinning it there), else the base.
    pub(super) fn pick_volume(&mut self, t: usize) {
        match self.sel_4d_layer().and_then(|i| self.stack.layers.get_mut(i)) {
            Some(l) => l.t = LayerT::Fixed(t.min(l.vol.nt - 1)),
            None => self.nav.t = t,
        }
    }

    /// Open the panel on `m` and focus it; if it already shows `m`, focus it, or close it if it has the focus already
    /// (a panel left open while working in a pane is reached with its key, not closed by it).
    pub(super) fn toggle_meta(&mut self, m: Meta) {
        if self.panels.meta == Some(m) && self.panels.meta_focus {
            self.panels.meta = None;
            self.panels.meta_focus = false;
        } else {
            self.panels.meta = Some(m);
            self.panels.meta_focus = true;
        }
        self.set_win_focus(false);
    }

    /// Scroll the help box by `d` lines, within what its last drawing found (`Hits::help_max`).
    pub fn scroll_help(&mut self, d: isize) {
        let max = self.pointer.hits.borrow().help_max;
        let s = &mut self.panels.help_scroll;
        *s = ((*s).min(max) as isize).saturating_add(d).clamp(0, max as isize) as usize;
    }

    pub fn scroll_meta(&mut self, d: isize) {
        if let Some(m) = self.panels.meta {
            let max = self.pointer.hits.borrow().panel_max;
            let s = &mut self.panels.meta_scroll[m.index()];
            *s = ((*s).min(max) as isize).saturating_add(d).clamp(0, max as isize) as usize;
        }
    }
}
