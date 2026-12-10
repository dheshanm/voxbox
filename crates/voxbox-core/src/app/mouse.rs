//! Mouse handling: clicks, drags, scrolling and double-clicks on every part of the screen.

use super::*;

/// The mouse: where the last frame drew what, and what the pointer is doing.
pub struct Pointer {
    /// Screen regions from the last frame (set while drawing).
    pub hits: RefCell<Hits>,
    pub(super) drag: Option<Drag>,
    /// Where the mouse pointer is (for hover highlights), when the terminal reports motion.
    pub hover: Option<(u16, u16)>,
    /// The last left click (time, column, row), to spot double-clicks.
    pub last_click: Option<(web_time::Instant, u16, u16)>,
}

/// Two clicks this close in time (and place) are a double-click.
pub const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// A mouse drag in progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Drag {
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

impl App {
    /// Pane (and its image geometry) under a cell.
    /// The image whose layer strip label is under (col, row), as a layer selection.
    fn strip_label_at(&self, col: u16, row: u16) -> Option<usize> {
        let hits = self.pointer.hits.borrow();
        hits.strip_labels.iter().find(|(_, r)| r.contains((col, row).into())).map(|l| l.0)
    }

    /// The layer strip thumbnail under (col, row): the image it shows (a layer selection), its plane and geometry.
    fn strip_at(&self, col: u16, row: u16) -> Option<(usize, Plane, ImageGeom)> {
        let hits = self.pointer.hits.borrow();
        hits.strip.iter().find(|(_, _, r, _)| r.contains((col, row).into())).map(|(s, p, _, g)| (*s, *p, *g))
    }

    /// The geometry of the layer strip's thumbnail of image `sel` in plane `p`, as last drawn.
    fn thumb_geom(&self, sel: usize, p: Plane) -> Option<ImageGeom> {
        self.pointer.hits.borrow().strip.iter().find(|t| t.0 == sel && t.1 == p).map(|t| t.3)
    }

    fn pane_at(&self, col: u16, row: u16) -> Option<(Plane, Option<ImageGeom>)> {
        let hits = self.pointer.hits.borrow();
        hits.panes.iter().find(|(_, r, _)| r.contains((col, row).into())).map(|(p, _, g)| (*p, *g))
    }

    fn geom_of(&self, p: Plane) -> Option<ImageGeom> {
        self.pointer.hits.borrow().panes.iter().find(|(q, _, _)| *q == p).and_then(|(_, _, g)| *g)
    }

    /// Put the cursor on the voxel under (col, row) in plane `p`.
    fn point(&mut self, p: Plane, g: ImageGeom, col: u16, row: u16) {
        let Some(v) = &self.vol else { return };
        let (x, y) = g.voxel(col, row);
        self.nav.cursor = p.from_xy(v.canon.dims, self.nav.cursor, x, y, self.display.radiological);
    }

    /// Mouse in the lightbox: a click on a tile goes to its slice (and the point clicked), a drag follows the pointer
    /// on that tile, a double-click opens the zoom view there, the wheel steps from tile to tile. Returns false for
    /// events it doesn't take (right-drag window/level) so the normal handling applies.
    fn lightbox_mouse(&mut self, m: MouseEvent, double: bool) -> bool {
        if self.layout.lightbox.is_none() {
            return false;
        }
        let (col, row) = (m.column, m.row);
        let p = self.nav.active;
        let n = p.normal();
        let (inside, tile) = {
            let h = self.pointer.hits.borrow();
            let pos = (col, row).into();
            (
                h.panes.iter().any(|(_, r, _)| r.contains(pos)),
                h.tiles.iter().position(|t| t.1.contains(pos)).map(|i| (i, h.tiles[i])),
            )
        };
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if inside => {
                self.panels.meta_focus = false;
                self.lb_step(if m.kind == MouseEventKind::ScrollUp { 1 } else { -1 });
                true
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((i, (sl, _, g))) = tile else { return inside };
                self.panels.meta_focus = false;
                self.set_win_focus(false);
                self.nav.cursor[n] = sl;
                self.point(p, g, col, row);
                self.pointer.drag = Some(Drag::Tile(i));
                if double {
                    self.pointer.drag = None;
                    self.go(View::Zoom);
                }
                true
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                let Some(Drag::Tile(i)) = self.pointer.drag else { return false };
                let t = self.pointer.hits.borrow().tiles.get(i).copied();
                if let Some((sl, _, g)) = t {
                    self.nav.cursor[n] = sl;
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
            let h = self.pointer.hits.borrow();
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
                    self.pointer.drag = None;
                    self.go_back();
                } else if let Some(v) = at(main) {
                    let z = self.layout.zooms[v.plane.index()].factor;
                    let start = v.frame.clamp_center(z, self.zoom_center(v.plane));
                    self.pointer.drag = Some(Drag::Pan { col, row, start, moved: false });
                } else if let Some(v) = at(thumb) {
                    self.pointer.drag = Some(Drag::Overview);
                    self.overview_to(v, col, row);
                } else {
                    return false;
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.pointer.drag {
                Some(Drag::Pan { col: c0, row: r0, start, moved }) => {
                    let Some(v) = main else { return true };
                    let (dc, dr) = (col as f64 - c0 as f64, row as f64 - r0 as f64);
                    if moved || dc != 0.0 || dr != 0.0 {
                        let (kx, ky) = v.geom.voxels_per_cell();
                        let z = self.layout.zooms[v.plane.index()].factor;
                        self.set_zoom(v.plane, z, (start.0 - dc * kx, start.1 - dr * ky));
                        self.pointer.drag = Some(Drag::Pan { col: c0, row: r0, start, moved: true });
                    }
                }
                Some(Drag::Overview) => {
                    if let Some(v) = thumb {
                        self.overview_to(v, col, row);
                    }
                }
                _ => return false,
            },
            MouseEventKind::Up(MouseButton::Left) => match self.pointer.drag.take() {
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
        let dragging = self.pointer.drag == Some(Drag::Volume);
        let pause = matches!(
            (m.kind, at),
            (MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::Down(MouseButton::Left), Some(_))
        );
        if pause {
            // a volume picked by hand stops playback there
            self.playback.run = None;
        }
        match (m.kind, at) {
            // the plot shows what ←→ step (`series_src`): the selected 4D layer, else the base
            (MouseEventKind::ScrollUp, Some(_)) => self.step_volume(1),
            (MouseEventKind::ScrollDown, Some(_)) => self.step_volume(-1),
            (MouseEventKind::Down(MouseButton::Left), Some(h)) => {
                self.pick_volume(h.volume_at(m.column));
                self.pointer.drag = Some(Drag::Volume);
            }
            (MouseEventKind::Drag(MouseButton::Left), _) if dragging => {
                let last = self.pointer.hits.borrow().ts;
                if let Some(h) = last {
                    self.pick_volume(h.volume_at(m.column));
                }
            }
            (MouseEventKind::Up(_), _) if dragging => self.pointer.drag = None,
            _ => return false,
        }
        true
    }

    /// Centre the zoomed view on the overview position under (col, row).
    fn overview_to(&mut self, thumb: ViewHit, col: u16, row: u16) {
        let (x, y) = thumb.geom.point(col, row);
        let (x, y) = (x.clamp(0.0, thumb.frame.w as f64), y.clamp(0.0, thumb.frame.h as f64));
        let z = self.layout.zooms[thumb.plane.index()].factor;
        self.set_zoom(thumb.plane, z, (x, y));
    }

    /// A left click at (col, row) now: is it the second of a double-click? (Same row, at most a column apart,
    /// within [`DOUBLE_CLICK`].) A double-click is consumed, so a third click starts afresh.
    fn double_click(&mut self, col: u16, row: u16) -> bool {
        let now = web_time::Instant::now();
        let double = self.pointer.last_click.is_some_and(|(t, c, r)| {
            r == row && c.abs_diff(col) <= 1 && now.saturating_duration_since(t) <= DOUBLE_CLICK
        });
        self.pointer.last_click = if double { None } else { Some((now, col, row)) };
        double
    }

    /// A drag begun on a layers panel row: the selected image follows the pointer through the stack (row by row, as
    /// ⇧↑↓ moves it), staying in the top or bottom row shown when the pointer goes past them. False for events it
    /// doesn't take.
    fn layer_drag(&mut self, m: MouseEvent) -> bool {
        if self.pointer.drag != Some(Drag::Layer) {
            return false;
        }
        match m.kind {
            MouseEventKind::Drag(MouseButton::Left) => {
                let target = {
                    let h = self.pointer.hits.borrow();
                    let at = h.layer_stack.iter().find(|(_, y)| *y == m.row).map(|s| s.0);
                    let top = h.layer_stack.iter().min_by_key(|s| s.1).copied();
                    let bottom = h.layer_stack.iter().max_by_key(|s| s.1).copied();
                    at.or(match (top, bottom) {
                        (Some((r, y)), _) if m.row < y => Some(r),
                        (_, Some((r, y))) if m.row > y => Some(r),
                        _ => None,
                    })
                };
                if let Some(t) = target.map(|t| t.min(self.stack.layers.rows() - 1)) {
                    loop {
                        let cur = self.stack.layers.row_of(self.stack.sel);
                        if cur == t {
                            break;
                        }
                        // rows are listed bottom of the stack first: up the panel is down the stack
                        self.stack.sel = self.stack.layers.shift(self.stack.sel, t < cur);
                        if self.stack.layers.row_of(self.stack.sel) == cur {
                            break;
                        }
                    }
                }
            }
            MouseEventKind::Up(_) => self.pointer.drag = None,
            _ => return false,
        }
        true
    }

    pub fn handle_mouse(&mut self, m: MouseEvent) {
        let (col, row) = (m.column, m.row);
        if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Drag(_)) {
            self.pointer.hover = Some((col, row));
            if m.kind == MouseEventKind::Moved {
                if self.panels.menu.is_some() {
                    self.menu_mouse(m);
                }
                return;
            }
        }
        let double = m.kind == MouseEventKind::Down(MouseButton::Left) && self.double_click(col, row);
        if self.panels.show_help || self.panels.show_about {
            if self.panels.show_help && !self.panels.show_about {
                match m.kind {
                    MouseEventKind::ScrollUp => self.scroll_help(-3),
                    MouseEventKind::ScrollDown => self.scroll_help(3),
                    _ => {}
                }
            }
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.panels.show_help = false;
                self.panels.show_about = false;
                self.req.clear = self.graphics().is_some();
            }
            return;
        }
        // the menubar, and the open menu (which takes every event until it closes); over the picker too
        if self.modes.goto.is_none() && self.modes.jump.is_none() && self.menu_mouse(m) {
            return;
        }
        // a key hint: the click is that keypress (in the panel, with the panel focused, as its keys need)
        if m.kind == MouseEventKind::Down(MouseButton::Left) {
            let (key, in_panel) = {
                let h = self.pointer.hits.borrow();
                let pos = (col, row).into();
                (h.keys.iter().find(|k| k.0.contains(pos)).map(|k| k.1), h.panel.is_some_and(|r| r.contains(pos)))
            };
            if let Some(k) = key {
                if in_panel && self.files.picker.is_none() && self.modes.goto.is_none() {
                    self.panels.meta_focus = true;
                    self.set_win_focus(false);
                }
                self.handle_key(k);
                return;
            }
        }
        if self.modes.goto.is_some() {
            return;
        }
        // a click in the magnifier puts the cursor there and ends jump mode (without a drag: the magnifier goes, and
        // what comes back under the pointer is another pane); a double-click can't then open the zoom view
        if self.modes.jump.is_some() && m.kind == MouseEventKind::Down(MouseButton::Left) {
            let mag = self.pointer.hits.borrow().jump_mag.filter(|(r, _)| r.contains((col, row).into()));
            if let (Some((_, g)), Some(j)) = (mag, &self.modes.jump) {
                let p = j.plane;
                self.point(p, g, col, row);
                self.end_jump();
                self.pointer.last_click = None;
                return;
            }
        }
        // any other click, or the wheel, ends jump mode where it got to, then does what it always does
        if self.modes.jump.is_some() && !matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Up(_)) {
            self.end_jump();
        }
        if self.files.picker.is_some() {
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
            && self.pointer.hits.borrow().header_window.is_some_and(|r| r.contains((col, row).into()))
        {
            self.panels.meta = Some(Meta::Layers);
            self.set_win_focus(true);
            return;
        }
        let in_panel = self.pointer.hits.borrow().panel.is_some_and(|r| r.contains((col, row).into()));
        // the plot or the gradients strip under it: both pick the volume
        let ts = {
            let h = self.pointer.hits.borrow();
            [h.ts, h.grad].into_iter().flatten().find(|h| h.panel.contains((col, row).into()))
        };
        if !in_panel
            && ts.is_none()
            && self.pointer.drag != Some(Drag::Volume)
            && self.layout.zoom.is_some()
            && self.zoom_mouse(m, double)
        {
            return;
        }
        if !in_panel && ts.is_none() && self.pointer.drag != Some(Drag::Volume) && self.lightbox_mouse(m, double) {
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
                        let h = self.pointer.hits.borrow();
                        let pos = (col, row).into();
                        (
                            h.panel_tabs.iter().find(|(_, r)| r.contains(pos)).map(|t| t.0),
                            h.layer_dots.iter().find(|(_, r)| r.contains(pos)).map(|d| d.0),
                        )
                    };
                    if let Some(t) = tab {
                        self.panels.meta = Some(t);
                    } else if let Some(sel) = dot {
                        // the dot: select that row and show / hide it
                        self.stack.sel = sel;
                        self.toggle_selected();
                    } else if self.panels.meta == Some(Meta::Layers) {
                        let hit = self.pointer.hits.borrow().layer_rows.iter().find(|(_, y)| *y == row).map(|r| r.0);
                        if let Some(sel) = hit {
                            // select it; a drag from here moves it through the stack
                            self.stack.sel = sel;
                            self.pointer.drag = Some(Drag::Layer);
                        }
                    }
                    self.panels.meta_focus = true;
                    self.set_win_focus(false);
                } else if let Some(sel) = self.strip_label_at(col, row) {
                    // a layer strip label: select that image (the display keys act on it)
                    self.stack.sel = sel;
                } else if let Some((sel, p, g)) = self.strip_at(col, row) {
                    // a layer thumbnail: the first click selects that image (the display keys act on it) and focuses
                    // its plane's pane, leaving the cursor; once both are current, clicks and drags move the cursor
                    // as in the pane (no double-click zoom: that is the panes')
                    if self.stack.sel == sel && self.nav.active == p && !self.panels.meta_focus {
                        self.point(p, g, col, row);
                        self.pointer.drag = Some(Drag::Thumb(sel, p));
                    } else {
                        self.stack.sel = sel;
                        self.focus(p);
                    }
                } else if let Some((p, g)) = self.pane_at(col, row) {
                    self.focus(p);
                    if let Some(g) = g {
                        self.point(p, g, col, row);
                        self.pointer.drag = Some(Drag::Cursor(p));
                    }
                    // a double-click opens the zoom view on this pane
                    if double {
                        self.pointer.drag = None;
                        self.go(View::Zoom);
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.pointer.drag {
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
                    self.pointer.drag = Some(Drag::Window { col, row, start });
                }
            }
            MouseEventKind::Drag(MouseButton::Right) => {
                if let Some(Drag::Window { col: c0, row: r0, start }) = self.pointer.drag {
                    // right/left: wider/narrower window (less/more contrast); up/down: brighter/darker
                    let dx = col as f32 - c0 as f32;
                    let dy = row as f32 - r0 as f32;
                    let w = start.width() * (dx * 0.03).exp();
                    self.set_window(start.center() + dy * 0.02 * start.width(), w);
                }
            }
            MouseEventKind::Up(_) => self.pointer.drag = None,
            _ => {}
        }
    }
}
