//! Jump mode (`'`): a grid over the active view with a label on every intersection. Pressing a label puts the
//! cursor there and narrows the grid to the cells around that point, so a few keys reach any voxel.
//!
//! Everything is in display slice coordinates (see `render::view`): continuous, voxel `(i, j)` covers
//! `[i, i+1) × [j, j+1)`, x to the right and y down, as drawn.
//!
//! The view stays as it is while the labels have room; once they would crowd, it zooms in about the pick (see
//! [`view`]).

use super::view::{Frame, Region};

/// Cells along each axis; the grid has `CELLS + 1` intersections along each.
pub const CELLS: usize = 5;

/// Intersection labels in reading order (left to right, top to bottom): one per intersection.
pub const LABELS: &str = "abcdefghijklmnopqrstuvwxyz0123456789";

/// Room the labels need: neighbouring intersections at least this many label sizes apart, along each axis.
pub const ROOM: f64 = 1.5;

/// When the view must magnify, the grid then spans this much of it: as far as it can while the edge labels stay
/// clear of the view's edges. Each pick shrinks the grid 2.5×, so a magnified view usually lasts two picks.
pub const FILL: f64 = 0.85;

const _: () = assert!(LABELS.len() == (CELLS + 1) * (CELLS + 1));

/// How a view shows jump mode's grid: whole, with its lines and labels, or (on the pane beside the magnifier, see
/// `ui::panes`) only its outline, showing where the magnifier looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpMark {
    pub grid: JumpGrid,
    pub labels: bool,
}

/// A grid over `region` of a `w`×`h` slice. The region always lies on the slice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpGrid {
    pub region: Region,
    pub w: usize,
    pub h: usize,
}

impl JumpGrid {
    /// A grid over the part of `region` that lies on the `w`×`h` slice.
    pub fn new(region: Region, w: usize, h: usize) -> JumpGrid {
        let (wf, hf) = (w as f64, h as f64);
        let region = Region {
            x0: region.x0.clamp(0.0, wf),
            x1: region.x1.clamp(0.0, wf),
            y0: region.y0.clamp(0.0, hf),
            y1: region.y1.clamp(0.0, hf),
        };
        JumpGrid { region, w, h }
    }

    /// Size of one cell (x, y), in voxels.
    pub fn cell(&self) -> (f64, f64) {
        (self.region.width() / CELLS as f64, self.region.height() / CELLS as f64)
    }

    /// Grid line positions along x (the `CELLS + 1` columns of intersections, left to right).
    pub fn xs(&self) -> impl Iterator<Item = f64> + '_ {
        let (cx, _) = self.cell();
        (0..=CELLS).map(move |i| self.region.x0 + i as f64 * cx)
    }

    /// Grid line positions along y (top to bottom).
    pub fn ys(&self) -> impl Iterator<Item = f64> + '_ {
        let (_, cy) = self.cell();
        (0..=CELLS).map(move |j| self.region.y0 + j as f64 * cy)
    }

    /// Every intersection with its label, in reading order.
    pub fn points(&self) -> impl Iterator<Item = (char, (f64, f64))> + '_ {
        let (cx, cy) = self.cell();
        LABELS.chars().enumerate().map(move |(n, c)| {
            let (i, j) = (n % (CELLS + 1), n / (CELLS + 1));
            (c, (self.region.x0 + i as f64 * cx, self.region.y0 + j as f64 * cy))
        })
    }

    /// The intersection labelled `c` (either case).
    pub fn point(&self, c: char) -> Option<(f64, f64)> {
        let c = c.to_ascii_lowercase();
        self.points().find(|(l, _)| *l == c).map(|(_, p)| p)
    }

    /// Pick the intersection labelled `c`: the point, and the grid over the cells around it (one cell either side,
    /// on the slice).
    pub fn pick(&self, c: char) -> Option<((f64, f64), JumpGrid)> {
        let (px, py) = self.point(c)?;
        let (cx, cy) = self.cell();
        let next = Region { x0: px - cx, x1: px + cx, y0: py - cy, y1: py + cy };
        Some(((px, py), JumpGrid::new(next, self.w, self.h)))
    }

    /// The voxel at point `p`, clamped to the slice.
    pub fn voxel(&self, (x, y): (f64, f64)) -> (usize, usize) {
        let clamp = |v: f64, n: usize| (v.floor().max(0.0) as usize).min(n.saturating_sub(1));
        (clamp(x, self.w), clamp(y, self.h))
    }

    /// Too small to refine further: no more than 2 voxels across either way, so another grid could not pick
    /// anything its parent couldn't.
    pub fn done(&self) -> bool {
        self.region.width() <= 2.0 && self.region.height() <= 2.0
    }
}

/// The zoom and centre (display coordinates) to show while `grids` are up: the first grid, then one per pick, the
/// last being current. The view starts as zoom `z0` centred on `c0` and stays that way while neighbouring labels
/// (`label`: width and height in canvas pixels) have [`ROOM`]. Once they don't, it zooms in about the grid's
/// centre, the pick, which so stays put on screen, until the grid spans [`FILL`] of the view (or as far as the
/// view zooms), moving only as far as it must to keep the grid in view.
///
/// A pure function of the picks so far: Backspace gets the earlier view back, and a resize works it out afresh.
pub fn view(
    frame: &Frame,
    z0: f64,
    c0: (f64, f64),
    grids: impl IntoIterator<Item = JumpGrid>,
    label: (f64, f64),
) -> (f64, (f64, f64)) {
    // the first grid covers the whole view: magnifying can't help it
    grids.into_iter().skip(1).fold((z0, c0), |(z, c), g| {
        if roomy(frame, z, &g, label) {
            return (z, c);
        }
        let (ex, ey) = frame.extent(1.0);
        let (gw, gh) = (g.region.width().max(1e-9), g.region.height().max(1e-9));
        let z1 = (ex * FILL / gw).min(ey * FILL / gh).min(frame.max_zoom());
        if z1 <= z * 1.001 {
            return (z, c);
        }
        // zoom about the grid's centre (as `App::zoom_by` does about its anchor), then shift only as far as needed
        // to have the grid in view, and the view on the slice
        let a = g.region.center();
        let k = z / z1;
        let c1 = (a.0 + (c.0 - a.0) * k, a.1 + (c.1 - a.1) * k);
        let (vx, vy) = frame.extent(z1);
        let fit = |c: f64, e: f64, lo: f64, hi: f64, n: f64| {
            if e >= n {
                return n / 2.0; // as `Frame::clamp_center`: an axis the view can't fill stays centred
            }
            // centres that keep [lo, hi] in view, within those that keep the view on the slice
            let (a, b) = ((hi - e / 2.0).max(e / 2.0), (lo + e / 2.0).min(n - e / 2.0));
            if a <= b { c.clamp(a, b) } else { ((lo + hi) / 2.0).clamp(e / 2.0, n - e / 2.0) }
        };
        let c1 = (
            fit(c1.0, vx, g.region.x0, g.region.x1, frame.w as f64),
            fit(c1.1, vy, g.region.y0, g.region.y1, frame.h as f64),
        );
        (z1, c1)
    })
}

/// The zoom and centre that frame grid `g`: spanning [`FILL`] of the view, or the whole slice when that is
/// larger (never zoomed out past the fit, nor in past the view's limit). Where the magnifier starts.
pub fn framing(frame: &Frame, g: &JumpGrid) -> (f64, (f64, f64)) {
    let (ex, ey) = frame.extent(1.0);
    let (gw, gh) = (g.region.width().max(1e-9), g.region.height().max(1e-9));
    let z = (ex * FILL / gw).min(ey * FILL / gh).clamp(1.0, frame.max_zoom());
    (z, g.region.center())
}

/// Whether `g`'s labels have [`ROOM`] at zoom `z`: its cells are wide and tall enough on the canvas.
fn roomy(frame: &Frame, z: f64, g: &JumpGrid, (lw, lh): (f64, f64)) -> bool {
    let (ex, ey) = frame.extent(z);
    let (cx, cy) = g.cell();
    let (px, py) = (cx * frame.cw as f64 / ex, cy * frame.ch as f64 / ey);
    px >= ROOM * lw && py >= ROOM * lh
}
