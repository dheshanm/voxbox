//! Which view is up (panes, zoom, lightbox), going back, the zoom view's pan and zoom, and `S` snapshots.

use super::*;

/// Which view is up: the zoom view and its zoom per plane, the lightbox, and the views to go back to.
pub struct Layout {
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

impl App {
    /// `S`: save what the active pane (the zoomed view, when open) shows as a PNG in `snap_dir`, at a resolution of its
    /// own (`snapshot::pane_image`), crosshair included. The footer says where it went (or why it couldn't).
    pub fn save_snapshot(&mut self) {
        if self.layout.lightbox.is_some() {
            self.save_lightbox();
            return;
        }
        let Some(vol) = self.vol.as_deref() else { return };
        let plane = self.layout.zoom.unwrap_or(self.nav.active);
        let shown = self.pointer.hits.borrow().shown.iter().find(|(p, ..)| *p == plane).map(|&(_, f, r)| (f, r));
        let t = (vol.nt > 1).then_some(self.nav.t);
        let n = self.nav.cursor[plane.normal()] + 1;
        let name = snapshot::default_name(&snapshot::stem(vol), plane, n, t, self.layout.zoom.is_some());
        let r = shown
            .ok_or_else(|| format!("the {} pane is not on screen", plane.title()))
            .and_then(|(frame, region)| snapshot::pane_image(self, plane, frame, region))
            .and_then(|img| {
                let path = snapshot::free_path(&self.host.snap_dir, &name);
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
        let plane = self.nav.active;
        let (slices, cols) = {
            let h = self.pointer.hits.borrow();
            (h.tiles.iter().map(|t| t.0).collect::<Vec<_>>(), h.lb_cols as usize)
        };
        let t = (vol.nt > 1).then_some(self.nav.t);
        let name = snapshot::lightbox_name(&snapshot::stem(vol), plane, t);
        let r = (!slices.is_empty())
            .then_some(())
            .ok_or_else(|| "the lightbox is not on screen".to_string())
            .and_then(|()| {
                let k = snapshot::lightbox_scale(vol, plane, cols);
                snapshot::lightbox_image(self, plane, &slices, cols, k, self.display.radiological)
            })
            .and_then(|img| {
                let path = snapshot::free_path(&self.host.snap_dir, &name);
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
        let mut c = self.layout.lb_extent.borrow_mut();
        match &*c {
            // while playing, the tiles stay on the slices they showed: motion between volumes doesn't shift them
            Some((p, t, e)) if *p == v.path && (*t == self.nav.t || self.playback.run.is_some()) => *e,
            _ => {
                let e = crate::render::lightbox::extent(v, self.nav.t);
                *c = Some((v.path.clone(), self.nav.t, e));
                e
            }
        }
    }

    /// What fills the screen now.
    pub fn view(&self) -> View {
        match (self.layout.zoom, self.layout.lightbox) {
            (Some(_), _) => View::Zoom,
            (None, Some(_)) => View::Lightbox,
            (None, None) => View::Panes,
        }
    }

    /// Show `to`: the zoom view on the active plane (the cursor's slice), the lightbox as it was last closed, or the
    /// panes. Images are sent again when the lightbox opens or closes.
    pub(super) fn show(&mut self, to: View) {
        let had_lb = self.layout.lightbox.is_some();
        if let Some(l) = self.layout.lightbox.take() {
            self.layout.lb_last = l;
        }
        self.layout.zoom = None;
        match to {
            View::Panes => {}
            View::Zoom => self.layout.zoom = Some(self.nav.active),
            View::Lightbox => self.layout.lightbox = Some(self.layout.lb_last),
        }
        if had_lb != self.layout.lightbox.is_some() {
            self.req.clear = self.graphics().is_some();
        }
    }

    /// Go on to `to`, remembering the view left so that Esc / Backspace come back to it. A view already on the way
    /// back is gone back to instead (`z` and `m` in turn don't pile up a trail to undo).
    pub(super) fn go(&mut self, to: View) {
        let from = self.view();
        if from == to {
            return;
        }
        match self.layout.back.iter().position(|&v| v == to) {
            Some(i) => self.layout.back.truncate(i),
            None => self.layout.back.push(from),
        }
        self.show(to);
    }

    /// Esc / Backspace: back to the view this one was opened from (the panes, if none).
    pub(super) fn go_back(&mut self) {
        let to = self.layout.back.pop().unwrap_or(View::Panes);
        self.show(to);
    }

    /// Where Esc / Backspace go from here, for the hints.
    pub fn back_label(&self) -> &'static str {
        match self.layout.back.last() {
            Some(View::Zoom) => "zoom",
            Some(View::Lightbox) => "lightbox",
            Some(View::Panes) | None => "panes",
        }
    }

    /// Move the cursor `d` tiles on in the lightbox as last drawn (from between two tiles, the first step lands on
    /// the next one that way), clamped to the first and last.
    pub(super) fn lb_step(&mut self, d: isize) {
        let n = self.nav.active.normal();
        let tiles: Vec<usize> = self.pointer.hits.borrow().tiles.iter().map(|t| t.0).collect();
        if tiles.is_empty() || d == 0 {
            return;
        }
        let cur = self.nav.cursor[n];
        let k = tiles.partition_point(|&s| s < cur) as isize;
        let on = tiles.get(k as usize) == Some(&cur);
        let to = if on || d < 0 { k.saturating_add(d) } else { k.saturating_add(d - 1) };
        self.nav.cursor[n] = tiles[to.clamp(0, tiles.len() as isize - 1) as usize];
    }

    /// `+` / `-` in the lightbox: fewer, bigger tiles or more, smaller ones (one column at a time, from the count
    /// asked for last, so keys that come before the next frame all count).
    pub(super) fn lb_cols(&mut self, d: i32) {
        let (drawn, most) = {
            let h = self.pointer.hits.borrow();
            (h.lb_cols.max(1), h.lb_max_cols.max(1))
        };
        if let Some(l) = self.layout.lightbox.as_mut() {
            let now = l.cols.unwrap_or(drawn).min(most) as i32;
            l.cols = Some((now + d).clamp(1, most as i32) as u16);
        }
    }

    /// The zoom view's last drawn geometry, if it shows plane `p`.
    pub(super) fn main_view(&self, p: Plane) -> Option<ViewHit> {
        self.pointer.hits.borrow().zoom_main.filter(|v| v.plane == p)
    }

    /// Canonical (x, y) of a plane's axes ↔ display slice coordinates (continuous).
    fn to_display(&self, p: Plane, (cx, cy): (f64, f64)) -> (f64, f64) {
        let Some(v) = &self.vol else { return (cx, cy) };
        let (ax, ay) = p.axes();
        let (w, h) = (v.canon.dims[ax] as f64, v.canon.dims[ay] as f64);
        (if p.mirror_x(self.display.radiological) { w - cx } else { cx }, h - cy)
    }

    fn display_to_canonical(&self, p: Plane, d: (f64, f64)) -> (f64, f64) {
        // the mapping is its own inverse
        self.to_display(p, d)
    }

    /// Current view centre of plane `p` in display coordinates (slice centre if never set).
    pub fn zoom_center(&self, p: Plane) -> (f64, f64) {
        let Some(v) = &self.vol else { return (0.0, 0.0) };
        let (ax, ay) = p.axes();
        let c = self.layout.zooms[p.index()]
            .center
            .unwrap_or((v.canon.dims[ax] as f64 / 2.0, v.canon.dims[ay] as f64 / 2.0));
        self.to_display(p, c)
    }

    /// Set plane `p`'s zoom and centre (display coordinates), clamped against the last drawn view when known.
    pub(super) fn set_zoom(&mut self, p: Plane, factor: f64, center: (f64, f64)) {
        let (factor, center) = match self.main_view(p) {
            Some(v) => {
                let f = factor.clamp(1.0, v.frame.max_zoom());
                (f, v.frame.clamp_center(f, center))
            }
            None => (factor.clamp(1.0, crate::render::view::MAX_ZOOM), center),
        };
        let c = self.display_to_canonical(p, center);
        self.layout.zooms[p.index()] = Zoom { factor, center: Some(c) };
    }

    /// The crosshair's display position in plane `p` (centre of the cursor voxel).
    pub(super) fn cursor_display(&self, p: Plane) -> Option<(f64, f64)> {
        let v = self.vol.as_ref()?;
        let (x, y) = p.cursor_xy(v.canon.dims, self.nav.cursor, self.display.radiological);
        Some((x as f64 + 0.5, y as f64 + 0.5))
    }

    /// Zoom plane `p` by `f`, keeping `anchor` (display coordinates) fixed on screen. Without an anchor: the
    /// crosshair if it is in view, else the view centre.
    pub fn zoom_by(&mut self, p: Plane, f: f64, anchor: Option<(f64, f64)>) {
        let z0 = self.layout.zooms[p.index()].factor;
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
                Some(c) if self.display.crosshair && (visible(c) || self.main_view(p).is_none()) => c,
                _ => c0,
            }
        });
        let k = z0 / z1;
        self.set_zoom(p, z1, (a.0 + (c0.0 - a.0) * k, a.1 + (c0.1 - a.1) * k));
    }

    /// Pan plane `p` by fractions of the visible extent.
    pub(super) fn pan(&mut self, p: Plane, fx: f64, fy: f64) {
        let z = self.layout.zooms[p.index()].factor;
        let Some(v) = self.main_view(p) else { return };
        let (ex, ey) = v.frame.extent(z);
        let c = v.frame.clamp_center(z, self.zoom_center(p));
        self.set_zoom(p, z, (c.0 + fx * ex, c.1 + fy * ey));
    }

    pub(super) fn center_on_cursor(&mut self, p: Plane) {
        if let Some(c) = self.cursor_display(p) {
            let z = self.layout.zooms[p.index()].factor;
            self.set_zoom(p, z, c);
        }
    }
}
