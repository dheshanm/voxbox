//! Which part of a slice a canvas shows.
//!
//! Coordinates are display-oriented slice voxels and continuous: voxel `(i, j)` covers `[i, i+1) × [j, j+1)`, with
//! x to the right and y down, as drawn. A [`Region`] is the rectangle of those coordinates that maps exactly onto a
//! canvas of `cw`×`ch` pixels. Fit mode, the zoomed view and the overview thumbnail all use this.
//!
//! `pa` (pixel aspect) is pixel height / pixel width on screen: 1 for protocol images, `cell_aspect / 2` for half
//! blocks.

/// A rectangle of slice coordinates shown on a canvas (may extend past the slice: that part is background).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
}

/// Everything that decides how a slice maps onto a canvas, except zoom and centre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Slice size in voxels and voxel size in mm (display x, y).
    pub w: usize,
    pub h: usize,
    pub sx: f64,
    pub sy: f64,
    /// Canvas size in pixels and pixel aspect.
    pub cw: usize,
    pub ch: usize,
    pub pa: f64,
}

/// Most zoom allowed: ×64, and never fewer than this many voxels across the view.
pub const MAX_ZOOM: f64 = 64.0;
pub const MIN_VOXELS: f64 = 4.0;

impl Region {
    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }

    pub fn center(&self) -> (f64, f64) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }

    /// Slice coordinates at canvas position (px, py) (pixels, continuous).
    pub fn voxel_at(&self, cw: usize, ch: usize, px: f64, py: f64) -> (f64, f64) {
        (self.x0 + px / cw as f64 * self.width(), self.y0 + py / ch as f64 * self.height())
    }

    /// Canvas position (pixels, continuous) of slice coordinates (x, y).
    pub fn pixel_of(&self, cw: usize, ch: usize, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x0) / self.width() * cw as f64, (y - self.y0) / self.height() * ch as f64)
    }

    /// Bits for cache keys.
    pub fn bits(&self) -> [u64; 4] {
        [self.x0.to_bits(), self.x1.to_bits(), self.y0.to_bits(), self.y1.to_bits()]
    }
}

impl Frame {
    /// mm per canvas pixel (horizontally) that fits the whole slice.
    fn fit_scale(&self) -> f64 {
        let (wmm, hmm) = (self.w as f64 * self.sx, self.h as f64 * self.sy);
        (wmm / self.cw.max(1) as f64).max(hmm / (self.ch.max(1) as f64 * self.pa))
    }

    /// Visible extent in voxels (x, y) at a zoom factor.
    pub fn extent(&self, zoom: f64) -> (f64, f64) {
        let s = self.fit_scale() / zoom.max(1e-9);
        (self.cw as f64 * s / self.sx, self.ch as f64 * s * self.pa / self.sy)
    }

    /// Largest zoom: ×64, or until only `MIN_VOXELS` voxels span the narrower direction of the view.
    pub fn max_zoom(&self) -> f64 {
        let (ex, ey) = self.extent(1.0);
        (ex.min(ey) / MIN_VOXELS).clamp(1.0, MAX_ZOOM)
    }

    /// Clamp a centre so the view stays on the slice (an axis the view can't fill stays centred).
    pub fn clamp_center(&self, zoom: f64, (cx, cy): (f64, f64)) -> (f64, f64) {
        let (ex, ey) = self.extent(zoom);
        let clamp = |c: f64, e: f64, n: f64| if e >= n { n / 2.0 } else { c.clamp(e / 2.0, n - e / 2.0) };
        (clamp(cx, ex, self.w as f64), clamp(cy, ey, self.h as f64))
    }

    /// The region shown at `zoom` (1 = whole slice fits) centred on `center` (clamped).
    pub fn region(&self, zoom: f64, center: (f64, f64)) -> Region {
        let (ex, ey) = self.extent(zoom);
        let (cx, cy) = self.clamp_center(zoom, center);
        Region { x0: cx - ex / 2.0, x1: cx + ex / 2.0, y0: cy - ey / 2.0, y1: cy + ey / 2.0 }
    }

    /// The whole slice, centred (letterboxed where the canvas shape differs).
    pub fn fit(&self) -> Region {
        self.region(1.0, (self.w as f64 / 2.0, self.h as f64 / 2.0))
    }

    /// Screen pixels per voxel horizontally at a zoom factor.
    pub fn pixels_per_voxel(&self, zoom: f64) -> f64 {
        self.cw as f64 / self.extent(zoom).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        // 100×50 voxels of 1×2 mm (100×100 mm) on a 200×100 px canvas of square pixels
        Frame { w: 100, h: 50, sx: 1.0, sy: 2.0, cw: 200, ch: 100, pa: 1.0 }
    }

    #[test]
    fn fit_letterboxes_the_longer_canvas_side() {
        let f = frame();
        // height-limited: 100 mm over 100 px -> 1 mm/px; width shows 200 mm = 200 voxels, centred
        let r = f.fit();
        assert_eq!(r, Region { x0: -50.0, x1: 150.0, y0: 0.0, y1: 50.0 });
        assert_eq!(f.pixels_per_voxel(1.0), 1.0);
        assert_eq!(f.max_zoom(), 50.0 / MIN_VOXELS);
    }

    #[test]
    fn zoom_halves_the_extent_and_clamps_to_the_slice() {
        let f = frame();
        let r = f.region(2.0, (50.0, 25.0));
        assert_eq!((r.width(), r.height()), (100.0, 25.0));
        // x: 100 voxels visible = whole slice width -> stays centred whatever the centre
        assert_eq!(f.region(2.0, (0.0, 25.0)).x0, 0.0);
        let r = f.region(4.0, (0.0, 0.0));
        assert_eq!((r.x0, r.y0), (0.0, 0.0), "pushed back onto the slice");
        let r = f.region(4.0, (1000.0, 1000.0));
        assert_eq!((r.x1, r.y1), (100.0, 50.0));
    }

    #[test]
    fn pixel_voxel_round_trip() {
        let f = frame();
        let r = f.region(3.0, (40.0, 20.0));
        for (x, y) in [(40.0, 20.0), (31.5, 17.25), (48.0, 23.0)] {
            let (px, py) = r.pixel_of(f.cw, f.ch, x, y);
            let (bx, by) = r.voxel_at(f.cw, f.ch, px, py);
            assert!((bx - x).abs() < 1e-9 && (by - y).abs() < 1e-9);
        }
        // the centre lands in the middle of the canvas
        assert_eq!(r.pixel_of(f.cw, f.ch, 40.0, 20.0), (100.0, 50.0));
    }

    #[test]
    fn half_block_pixels_are_tall() {
        // 2:1 cells -> square half-block pixels (pa 1); 2.4:1 cells -> pa 1.2: fewer rows of voxels fit
        let sq = Frame { pa: 1.0, ..frame() };
        let tall = Frame { pa: 1.2, ..frame() };
        assert!(tall.extent(1.0).1 >= sq.extent(1.0).1);
    }
}
