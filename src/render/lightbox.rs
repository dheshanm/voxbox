//! The lightbox: many evenly spaced slices of one plane side by side, for a quick look through a whole volume (QC).
//!
//! The slices are spread over the part of the volume that holds data: all-zero slices at either end (padding, or
//! what skull stripping left) are skipped, unless every slice is empty. How many fit is a layout question, answered
//! by [`fit`] in abstract units (terminal cells, for the viewer and `--snapshot -`).

use image::{Rgb, RgbImage};

use super::Plane;
use super::glyphs;
use crate::vol::Volume;

/// The viewer's tiles are at least this many cells wide (unless the area is narrower).
pub const MIN_TILE_COLS: u16 = 20;
/// Narrowest tile `-` (more columns) goes down to.
pub const MIN_TILE_COLS_MANUAL: u16 = 4;
/// Slices a `--snapshot` lightbox shows when it isn't told (and isn't drawn in the terminal).
pub const DEFAULT_N: usize = 24;
/// Most slices a `--snapshot` lightbox takes.
pub const MAX_N: usize = 256;

/// The first and last slice with data along each canonical axis (x, y, z).
pub type Extent = [(usize, usize); 3];

/// The first and last index along each canonical axis of any voxel of volume `t` that is neither zero nor NaN;
/// None if there is none.
pub fn extent(vol: &Volume, t: usize) -> Option<Extent> {
    let d = vol.canon.dims;
    let t = t.min(vol.nt.saturating_sub(1));
    let mut lo = d;
    let mut hi = [0usize; 3];
    let mut any = false;
    for k in 0..d[2] {
        for j in 0..d[1] {
            for i in 0..d[0] {
                let v = vol.at([i, j, k], t);
                if v != 0.0 && !v.is_nan() {
                    any = true;
                    for (a, x) in [i, j, k].into_iter().enumerate() {
                        lo[a] = lo[a].min(x);
                        hi[a] = hi[a].max(x);
                    }
                }
            }
        }
    }
    any.then(|| [(lo[0], hi[0]), (lo[1], hi[1]), (lo[2], hi[2])])
}

/// The slices along `plane`'s normal that the lightbox spreads its tiles over: those with data (`ext`, from
/// [`extent`]), or all of them (`full`, or when nothing has data).
pub fn range(vol: &Volume, plane: Plane, ext: Option<Extent>, full: bool) -> (usize, usize) {
    let n = plane.normal();
    match ext {
        Some(e) if !full => e[n],
        _ => (0, vol.canon.dims[n].saturating_sub(1)),
    }
}

/// `n` slices evenly spaced over `lo..=hi`, both ends included; the middle one for `n == 1`, every one when `n`
/// is at least the number of slices.
pub fn spread(lo: usize, hi: usize, n: usize) -> Vec<usize> {
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    let count = hi - lo + 1;
    match n {
        0 => Vec::new(),
        1 => vec![(lo + hi) / 2],
        n if n >= count => (lo..=hi).collect(),
        n => {
            let step = (hi - lo) as f64 / (n - 1) as f64;
            (0..n).map(|k| lo + (k as f64 * step).round() as usize).collect()
        }
    }
}

/// A lightbox layout, in the units of the area it was fitted to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub cols: u16,
    /// Rows in use (`n` tiles, filled row by row).
    pub rows: u16,
    /// Tiles.
    pub n: usize,
    /// Each column's width (the gap between columns not included).
    pub tile_w: u16,
    /// Each tile's image height (its label not included).
    pub img_h: u16,
}

/// Lay out tiles in `area` (width, height): `aspect` is an image's height per unit of width, each tile has a label
/// `label_h` high under its image and a `gap` beside it.
///
/// Automatic (`cols` None): as many columns as keep tiles at least `min_w` wide, as many rows as fit; then, for that
/// many tiles (at most `avail`), the column count that gives them the largest images. With `cols`: that many columns
/// (at most as many as are `MIN_TILE_COLS_MANUAL` wide).
pub fn fit(area: (u16, u16), aspect: f64, label_h: u16, gap: u16, min_w: u16, cols: Option<u16>, avail: usize) -> Grid {
    let (w, h) = (area.0.max(1), area.1.max(1));
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    // the column width, image height, rows and drawn image width (what "largest" compares) for c columns
    let shape = |c: u16| {
        let tw = (w.saturating_sub((c - 1) * gap) / c).max(1);
        let img_h = ((tw as f64 * aspect).round() as u16).clamp(1, h.saturating_sub(label_h).max(1));
        let rows = (h / (img_h + label_h)).max(1);
        let drawn = (tw as f64).min(img_h as f64 / aspect);
        (tw, img_h, rows, drawn)
    };
    let most = |min: u16| ((w + gap) / (min.max(1) + gap)).max(1);
    let avail = avail.max(1);
    let (c, n) = match cols {
        Some(c) => {
            let c = c.clamp(1, most(MIN_TILE_COLS_MANUAL));
            (c, (c as usize * shape(c).2 as usize).min(avail))
        }
        None => {
            let cmax = most(min_w);
            let n = (cmax as usize * shape(cmax).2 as usize).min(avail);
            // the largest images that still hold n tiles (of equals, fewer columns)
            let best = (1..=cmax)
                .filter(|&c| c as usize * shape(c).2 as usize >= n)
                .max_by(|a, b| shape(*a).3.total_cmp(&shape(*b).3).then(b.cmp(a)))
                .unwrap_or(cmax);
            (best, n)
        }
    };
    let c = c.min(n as u16).max(1);
    let (tw, img_h, _, _) = shape(c);
    Grid { cols: c, rows: n.div_ceil(c as usize) as u16, n, tile_w: tw, img_h }
}

/// The most columns of tiles at least `MIN_TILE_COLS_MANUAL` wide (with `gap` between) in `width`, and no more than
/// `avail`: as many as `fit` takes when told.
pub fn max_cols(width: u16, gap: u16, avail: usize) -> u16 {
    (((width + gap) / (MIN_TILE_COLS_MANUAL + gap)).max(1) as usize).min(avail.max(1)) as u16
}

/// Columns for `n` tiles of `aspect` (height / width) in a picture of its own: the fewest that make it at least as
/// wide as it is tall (about square, landscape rather than portrait).
pub fn default_cols(n: usize, aspect: f64) -> usize {
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 1.0 };
    let n = n.max(1);
    (1..=n).find(|&c| c as f64 >= n.div_ceil(c) as f64 * aspect).unwrap_or(n)
}

/// The size of `s` drawn by [`text`] at `scale` pixels per font pixel.
pub fn text_size(s: &str, scale: u32) -> (u32, u32) {
    let k = s.chars().count() as u32;
    (((glyphs::W as u32 + 1) * k + 1) * scale, (glyphs::H as u32 + 1) * scale)
}

/// Draw `s` (digits and lower-case letters) with its top-left corner at (x, y), on a box of `bg`; clipped to `img`.
pub fn text(img: &mut RgbImage, x: u32, y: u32, s: &str, fg: [u8; 3], bg: [u8; 3], scale: u32) {
    let scale = scale.max(1);
    let (bw, bh) = text_size(s, scale);
    let mut put = |px: u32, py: u32, c: [u8; 3]| {
        if px < img.width() && py < img.height() {
            img.put_pixel(px, py, Rgb(c));
        }
    };
    for py in y..y + bh {
        for px in x..x + bw {
            put(px, py, bg);
        }
    }
    for (i, ch) in s.chars().enumerate() {
        let Some(g) = glyphs::glyph(ch) else { continue };
        let gx = x + (1 + i as u32 * (glyphs::W as u32 + 1)) * scale;
        // the font's top row is blank for digits: start half a font pixel down
        let gy = y + scale / 2;
        for (r, row) in g.iter().enumerate() {
            for (col, b) in row.bytes().enumerate() {
                if b == b'#' {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            put(gx + col as u32 * scale + dx, gy + r as u32 * scale + dy, fg);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_includes_both_ends() {
        assert_eq!(spread(0, 10, 3), vec![0, 5, 10]);
        assert_eq!(spread(20, 165, 2), vec![20, 165]);
        let s = spread(20, 165, 24);
        assert_eq!((s.len(), s[0], s[23]), (24, 20, 165));
        assert!(s.windows(2).all(|w| w[0] < w[1]), "strictly increasing: {s:?}");
        // more asked for than there are: every slice
        assert_eq!(spread(3, 6, 10), vec![3, 4, 5, 6]);
        assert_eq!(spread(4, 4, 3), vec![4]);
        assert_eq!(spread(0, 9, 1), vec![4]);
        assert!(spread(0, 9, 0).is_empty());
    }

    #[test]
    fn fit_fills_the_area_with_tiles_at_least_the_minimum_width() {
        // 200×58 cells, square images (1 row per column): 9 columns of 21 (with gaps), 21+1 rows each: 2 rows
        let g = fit((200, 58), 1.0, 1, 1, 20, None, 1000);
        assert!(g.tile_w >= 20, "{g:?}");
        assert!(g.cols as usize * g.rows as usize >= g.n);
        assert!(g.cols as u32 * (g.tile_w as u32 + 1) <= 201);
        assert!(g.rows as u32 * (g.img_h as u32 + 1) <= 58);
        // half-height images (wide slices): more rows
        let wide = fit((200, 58), 0.5, 1, 1, 20, None, 1000);
        assert!(wide.n > g.n, "{wide:?} vs {g:?}");
    }

    #[test]
    fn fewer_slices_than_room_get_bigger_tiles() {
        let many = fit((200, 58), 0.5, 1, 1, 20, None, 1000);
        let few = fit((200, 58), 0.5, 1, 1, 20, None, 3);
        assert_eq!(few.n, 3);
        assert!(few.tile_w > many.tile_w, "{few:?} vs {many:?}");
        assert!(few.cols as usize * few.rows as usize >= 3);
    }

    #[test]
    fn fit_with_columns_given() {
        let g = fit((100, 40), 1.0, 1, 1, 20, Some(10), 1000);
        assert_eq!(g.cols, 10);
        assert_eq!(g.tile_w, 9);
        // 9 rows of image + 1 label: 4 rows
        assert_eq!((g.img_h, g.rows, g.n), (9, 4, 40));
        // never narrower than the manual minimum
        let g = fit((100, 40), 1.0, 1, 1, 20, Some(500), 1000);
        assert!(g.tile_w >= MIN_TILE_COLS_MANUAL, "{g:?}");
        // a tiny area still has one tile
        let g = fit((3, 2), 1.0, 1, 1, 20, None, 50);
        assert_eq!((g.cols, g.rows, g.n), (1, 1, 1));
    }

    #[test]
    fn default_columns_make_a_squarish_picture() {
        assert_eq!(default_cols(24, 1.0), 5);
        assert_eq!(default_cols(16, 1.0), 4);
        // tall slices: more columns
        assert!(default_cols(24, 1.5) > default_cols(24, 1.0));
        assert_eq!(default_cols(1, 1.0), 1);
        // 5 tiles 0.8 as tall as wide: 3 × 2 (landscape), not 2 × 3
        assert_eq!(default_cols(5, 0.8), 3);
    }

    #[test]
    fn text_is_drawn_inside_its_box() {
        let mut img = RgbImage::new(40, 20);
        text(&mut img, 2, 3, "91", [255, 255, 255], [10, 10, 10], 1);
        let (bw, bh) = text_size("91", 1);
        assert_eq!((bw, bh), (13, 9));
        assert_eq!(img.get_pixel(2, 3).0, [10, 10, 10]);
        assert!(img.pixels().any(|p| p.0 == [255, 255, 255]));
        assert_eq!(img.get_pixel(2 + bw, 3).0, [0, 0, 0], "nothing right of the box");
        // clipped, not a panic
        text(&mut img, 35, 15, "123", [255, 255, 255], [0, 0, 0], 2);
    }
}
