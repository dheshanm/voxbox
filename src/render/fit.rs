//! Fit a slice into a rectangle of terminal cells, keeping physical (mm) proportions.
//!
//! Drawing uses two pixels per cell (upper and lower half). With the usual font cell of 1:2 (width:height) those
//! pixels are square; `cell_aspect` (cell height / cell width) corrects for other fonts.

/// How a `w`×`h` slice maps onto a `cols`×`2*rows` pixel canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Displayed image size in canvas pixels.
    pub dw: usize,
    pub dh: usize,
    /// Offset of the image in the canvas (pixels).
    pub ox: usize,
    pub oy: usize,
    /// Canvas size (pixels).
    pub cw: usize,
    pub ch: usize,
    /// Voxels per displayed pixel along x and y.
    kx: f64,
    ky: f64,
}

impl Fit {
    pub fn new(w: usize, h: usize, sx: f64, sy: f64, cols: u16, rows: u16, cell_aspect: f64) -> Fit {
        let (cw, ch) = (cols as usize, rows as usize * 2);
        if w == 0 || h == 0 || cw == 0 || ch == 0 {
            return Fit { dw: 0, dh: 0, ox: 0, oy: 0, cw, ch, kx: 1.0, ky: 1.0 };
        }
        let pa = (cell_aspect / 2.0).max(0.1); // pixel height / pixel width
        let (pw_mm, ph_mm) = (w as f64 * sx, h as f64 * sy);
        // mm per pixel horizontally; vertical pixels are pa times taller
        let s = (pw_mm / cw as f64).max(ph_mm / (ch as f64 * pa));
        let dw = ((pw_mm / s).round() as usize).clamp(1, cw);
        let dh = ((ph_mm / (s * pa)).round() as usize).clamp(1, ch);
        Fit { dw, dh, ox: (cw - dw) / 2, oy: (ch - dh) / 2, cw, ch, kx: w as f64 / dw as f64, ky: h as f64 / dh as f64 }
    }

    /// Displayed pixel count (for comparing layouts).
    pub fn area(&self) -> usize {
        self.dw * self.dh
    }

    /// Source voxel ranges `[x0, x1) × [y0, y1)` covered by displayed pixel (x, y). When the image is shrunk this
    /// is several voxels (averaged, so fine-resolution images don't alias into speckle); when it is enlarged, the
    /// single voxel under the pixel centre.
    #[inline]
    pub fn footprint(&self, x: usize, y: usize, w: usize, h: usize) -> ((usize, usize), (usize, usize)) {
        let span = |p: usize, k: f64, n: usize| {
            if k <= 1.0 {
                let c = (((p as f64 + 0.5) * k) as usize).min(n - 1);
                (c, c + 1)
            } else {
                let a = ((p as f64 * k) as usize).min(n - 1);
                let b = (((p + 1) as f64 * k).round() as usize).clamp(a + 1, n);
                (a, b)
            }
        };
        (span(x, self.kx, w), span(y, self.ky, h))
    }

    /// Displayed pixel (relative to the image) at the centre of source voxel (x, y).
    pub fn dst(&self, x: usize, y: usize) -> (usize, usize) {
        let px = (((x as f64 + 0.5) / self.kx) as usize).min(self.dw.saturating_sub(1));
        let py = (((y as f64 + 0.5) / self.ky) as usize).min(self.dh.saturating_sub(1));
        (px, py)
    }
}
