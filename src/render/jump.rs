//! Jump mode (`'`): a grid over the active view with a label on every intersection. Pressing a label puts the
//! cursor there and narrows the grid to the cells around that point, so a few keys reach any voxel.
//!
//! Everything is in display slice coordinates (see `render::view`): continuous, voxel `(i, j)` covers
//! `[i, i+1) × [j, j+1)`, x to the right and y down, as drawn.

use super::view::{Frame, Region};

/// Cells along each axis; the grid has `CELLS + 1` intersections along each.
pub const CELLS: usize = 5;

/// Intersection labels in reading order (left to right, top to bottom): one per intersection.
pub const LABELS: &str = "abcdefghijklmnopqrstuvwxyz0123456789";

/// After a pick the view magnifies (when it must) so the grid spans this much of it, keeping the labels apart.
pub const FILL: f64 = 0.6;

const _: () = assert!(LABELS.len() == (CELLS + 1) * (CELLS + 1));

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

/// The zoom and centre (display coordinates) that make `grid` span [`FILL`] of a view framed by `frame`, when
/// that is more than the view's own zoom `z0`; None when the grid is big enough already. Without this the grid
/// would shrink on screen with every pick until its labels ran into each other, long before single voxels could
/// be told apart.
pub fn magnify(frame: &Frame, z0: f64, grid: &JumpGrid) -> Option<(f64, (f64, f64))> {
    let (ex, ey) = frame.extent(1.0);
    let (gw, gh) = (grid.region.width().max(1e-9), grid.region.height().max(1e-9));
    let z = (ex * FILL / gw).min(ey * FILL / gh).min(frame.max_zoom());
    (z > z0 * 1.001).then(|| (z, grid.region.center()))
}
