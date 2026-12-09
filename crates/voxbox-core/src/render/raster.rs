//! A slice region as RGB pixels, with crosshair and overview-box overlays. Both renderers start here: the image
//! renderer encodes it, the half-block renderer packs it two pixels per cell.

use super::cmap::{Colormap, Window};
use super::glyphs;
use super::jump::{JumpGrid, JumpMark};
use super::layer::{Overlay, colorize, sample_canvas};
use super::resample::resample_region;
use super::slice::Slice;
use super::view::Region;

/// `cw`×`ch` pixels; None where the canvas lies outside the slice (background).
pub struct Raster {
    pub cw: usize,
    pub ch: usize,
    pub px: Vec<Option<[u8; 3]>>,
    region: Region,
    w: usize,
    h: usize,
}

impl Raster {
    /// Resample `region` of the slice onto the canvas and colour it. NaN voxels inside the slice are black.
    pub fn new(
        s: &Slice,
        region: Region,
        cw: usize,
        ch: usize,
        window: Window,
        cmap: Colormap,
        smooth: bool,
    ) -> Raster {
        let r = (region.x0, region.x1, region.y0, region.y1);
        let v = resample_region(&s.px, s.w, s.h, r, cw, ch, smooth);
        let mut px = vec![None; cw * ch];
        let (wf, hf) = (s.w as f64, s.h as f64);
        for y in 0..ch {
            let (_, sy) = region.voxel_at(cw, ch, 0.0, y as f64 + 0.5);
            if !(0.0..hf).contains(&sy) {
                continue;
            }
            for x in 0..cw {
                let (sx, _) = region.voxel_at(cw, ch, x as f64 + 0.5, 0.0);
                if (0.0..wf).contains(&sx) {
                    px[y * cw + x] = Some(window.norm(v[y * cw + x]).map_or([0, 0, 0], |n| cmap.rgb(n)));
                }
            }
        }
        Raster { cw, ch, px, region, w: s.w, h: s.h }
    }

    /// Draw the visible layers over the slice, bottom first, blended by their opacity. Only pixels on the slice
    /// are touched: outside it stays background. `th` is the label outline thickness in pixels.
    pub fn composite(&mut self, o: &Overlay, th: i64) {
        if o.solo {
            for p in self.px.iter_mut().flatten() {
                *p = [0, 0, 0];
            }
            for layer in o.layers {
                self.blend_layer(o, layer, 1.0, th);
            }
            return;
        }
        let bs = o.base_style;
        let below = bs.below.min(o.layers.len());
        if bs.is_plain() {
            self.blend_layers(o, o.layers, th);
            return;
        }
        // the base is hidden, translucent or has layers under it: start from black, draw the layers under it, the
        // base at its opacity, then the layers over it
        let base: Vec<Option<[u8; 3]>> = self.px.clone();
        for p in self.px.iter_mut().flatten() {
            *p = [0, 0, 0];
        }
        self.blend_layers(o, &o.layers[..below], th);
        let a = bs.alpha();
        if a > 0.0 {
            for (p, b) in self.px.iter_mut().zip(base) {
                if let (Some(p), Some(b)) = (p.as_mut(), b) {
                    *p = blend(*p, b, a);
                }
            }
        }
        self.blend_layers(o, &o.layers[below..], th);
    }

    fn blend_layers(&mut self, o: &Overlay, layers: &[crate::render::layer::Layer], th: i64) {
        for layer in layers.iter().filter(|l| l.visible) {
            let a = layer.style.opacity();
            if a > 0.0 {
                self.blend_layer(o, layer, a, th);
            }
        }
    }

    /// One layer over the raster at opacity `a`.
    fn blend_layer(&mut self, o: &Overlay, layer: &crate::render::layer::Layer, a: f32, th: i64) {
        let vals = sample_canvas(o, layer, self.region, self.cw, self.ch);
        let cols = colorize(layer, &vals, self.cw, self.ch, th);
        for (p, c) in self.px.iter_mut().zip(cols) {
            if let (Some(p), Some(c)) = (p.as_mut(), c) {
                *p = blend(*p, c, a);
            }
        }
    }

    /// Canvas pixels whose centres lie on the slice (the same rule `new` colours by), clamped to the canvas:
    /// `x0..x1 × y0..y1`.
    fn slice_span(&self) -> (i64, i64, i64, i64) {
        let (ax, ay) = self.region.pixel_of(self.cw, self.ch, 0.0, 0.0);
        let (bx, by) = self.region.pixel_of(self.cw, self.ch, self.w as f64, self.h as f64);
        let first = |a: f64| (a - 0.5).ceil().max(0.0) as i64;
        (
            first(ax),
            ((bx - 0.5).ceil() as i64).min(self.cw as i64),
            first(ay),
            ((by - 0.5).ceil() as i64).min(self.ch as i64),
        )
    }

    fn set(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if (0..self.cw as i64).contains(&x) && (0..self.ch as i64).contains(&y) {
            self.px[y as usize * self.cw + x as usize] = Some(c);
        }
    }

    /// Crosshair through the centre of voxel `cursor`, `th` pixels thick, over the slice only, with a gap that
    /// keeps the cursor voxel itself visible: its vertical line in `colors[0]`, its horizontal one in `colors[1]`.
    /// Off-canvas parts are simply not drawn.
    pub fn crosshair(&mut self, (cx, cy): (usize, usize), colors: [[u8; 3]; 2], th: i64) {
        let [vertical, horizontal] = colors;
        let (fx, fy) = self.region.pixel_of(self.cw, self.ch, cx as f64 + 0.5, cy as f64 + 0.5);
        let (px, py) = (fx.floor() as i64, fy.floor() as i64);
        let ppx = self.cw as f64 / self.region.width();
        let ppy = self.ch as f64 / self.region.height();
        let gap_x = (ppx / 2.0).ceil() as i64 + th;
        let gap_y = (ppy / 2.0).ceil() as i64 + th;
        let (x0, x1, y0, y1) = self.slice_span();
        let half = th / 2;
        for y in y0..y1 {
            if (y - py).abs() > gap_y {
                for d in 0..th {
                    let x = px - half + d;
                    if (x0..x1).contains(&x) {
                        self.set(x, y, vertical);
                    }
                }
            }
        }
        for x in x0..x1 {
            if (x - px).abs() > gap_x {
                for d in 0..th {
                    let y = py - half + d;
                    if (y0..y1).contains(&y) {
                        self.set(x, y, horizontal);
                    }
                }
            }
        }
    }

    /// Mark `bx` (a region, in the same slice coordinates) on an overview: dim the slice outside it and outline it.
    pub fn overview_box(&mut self, bx: Region, color: [u8; 3], th: i64) {
        // only the part on the slice: a view wider than the slice (letterboxed) still gets all four sides drawn
        let (w, h) = (self.w as f64, self.h as f64);
        let bx = Region { x0: bx.x0.max(0.0), x1: bx.x1.min(w), y0: bx.y0.max(0.0), y1: bx.y1.min(h) };
        if bx.x1 <= bx.x0 || bx.y1 <= bx.y0 {
            return;
        }
        let (ax, ay) = self.region.pixel_of(self.cw, self.ch, bx.x0, bx.y0);
        let (bxp, byp) = self.region.pixel_of(self.cw, self.ch, bx.x1, bx.y1);
        let (l, t) = (ax.round() as i64, ay.round() as i64);
        let (r, b) = ((bxp.round() as i64 - 1).max(l), (byp.round() as i64 - 1).max(t));
        // the box covers the whole slice: nothing to mark
        let (x0, x1, y0, y1) = self.slice_span();
        if l <= x0 && t <= y0 && r >= x1 - 1 && b >= y1 - 1 {
            return;
        }
        for y in 0..self.ch as i64 {
            for x in 0..self.cw as i64 {
                if (x < l || x > r || y < t || y > b)
                    && let Some(c) = &mut self.px[y as usize * self.cw + x as usize]
                {
                    *c = c.map(|v| (v as f32 * 0.45) as u8);
                }
            }
        }
        for d in 0..th {
            for x in l..=r {
                self.set(x, t + d, color);
                self.set(x, b - d, color);
            }
            for y in t..=b {
                self.set(l + d, y, color);
                self.set(r - d, y, color);
            }
        }
    }
}

impl Raster {
    /// Jump mode's grid as `m` says: with its lines (see [`Raster::jump_grid`]; the labels are drawn separately),
    /// or only its outline.
    pub fn jump_mark(&mut self, m: &JumpMark, color: [u8; 3], th: i64) {
        if m.labels {
            self.jump_grid(&m.grid, color, th);
        } else {
            self.overview_box(m.grid.region, color, th);
        }
    }

    /// Jump mode: dim the slice outside the grid (when it covers less than the slice), then draw its lines, `th`
    /// pixels thick, half-blended over the image so the anatomy under them still shows.
    pub fn jump_grid(&mut self, g: &JumpGrid, color: [u8; 3], th: i64) {
        self.overview_box(g.region, color, th);
        let (ax, ay) = self.region.pixel_of(self.cw, self.ch, g.region.x0, g.region.y0);
        let (bx, by) = self.region.pixel_of(self.cw, self.ch, g.region.x1, g.region.y1);
        let (l, t, r, b) = (ax.round() as i64, ay.round() as i64, bx.round() as i64 - 1, by.round() as i64 - 1);
        if r < l || b < t {
            return;
        }
        // each line starts at its rounded position, pulled in so the outer ones stay inside the grid
        let start = |p: f64, lo: i64, hi: i64| (p.round() as i64 - th / 2).clamp(lo, (hi - th + 1).max(lo));
        for x in g.xs() {
            let x0 = start(self.region.pixel_of(self.cw, self.ch, x, 0.0).0, l, r);
            for x in x0..x0 + th {
                for y in t..=b {
                    self.mix(x, y, color, 0.55);
                }
            }
        }
        for y in g.ys() {
            let y0 = start(self.region.pixel_of(self.cw, self.ch, 0.0, y).1, t, b);
            for y in y0..y0 + th {
                for x in l..=r {
                    self.mix(x, y, color, 0.55);
                }
            }
        }
    }

    /// Jump mode labels, drawn into the pixels (for protocol images, where text can't go): each one a `bg` box
    /// with its glyph in `fg`, `scale` pixels per font pixel, centred on its intersection and kept on the canvas.
    pub fn jump_labels(&mut self, g: &JumpGrid, bg: [u8; 3], fg: [u8; 3], scale: i64) {
        let s = scale.max(1);
        let (bw, bh) = glyphs::label_box(s);
        for (c, (x, y)) in g.points() {
            let Some(rows) = glyphs::glyph(c) else { continue };
            let (px, py) = self.region.pixel_of(self.cw, self.ch, x, y);
            let x0 = (px.round() as i64 - bw / 2).clamp(0, (self.cw as i64 - bw).max(0));
            let y0 = (py.round() as i64 - bh / 2).clamp(0, (self.ch as i64 - bh).max(0));
            for dy in 0..bh {
                for dx in 0..bw {
                    let (gx, gy) = (dx / s - 1, dy / s - 1);
                    let ink = gx >= 0
                        && gy >= 0
                        && rows.get(gy as usize).and_then(|r| r.as_bytes().get(gx as usize)) == Some(&b'#');
                    self.set(x0 + dx, y0 + dy, if ink { fg } else { bg });
                }
            }
        }
    }

    /// Blend `c` at opacity `a` over pixel (x, y), if it is on the canvas (background becomes `c` at that opacity
    /// over black).
    fn mix(&mut self, x: i64, y: i64, c: [u8; 3], a: f32) {
        if (0..self.cw as i64).contains(&x) && (0..self.ch as i64).contains(&y) {
            let p = &mut self.px[y as usize * self.cw + x as usize];
            *p = Some(blend(p.unwrap_or([0, 0, 0]), c, a));
        }
    }
}

/// `c` over `p` at opacity `a`.
#[inline]
fn blend(p: [u8; 3], c: [u8; 3], a: f32) -> [u8; 3] {
    if a >= 1.0 { c } else { std::array::from_fn(|i| (p[i] as f32 * (1.0 - a) + c[i] as f32 * a).round() as u8) }
}
