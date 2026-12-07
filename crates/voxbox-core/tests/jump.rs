//! Jump mode's grid: labels, picking, narrowing, magnifying, and how it is drawn into images.

use voxbox_core::render::cmap::{Colormap, Window};
use voxbox_core::render::gfx::{Look, Marks, paint_with};
use voxbox_core::render::jump::{CELLS, FILL, JumpGrid, JumpMark, LABELS, framing, view};
use voxbox_core::render::slice::Slice;
use voxbox_core::render::view::{Frame, Region};

fn whole(w: usize, h: usize) -> JumpGrid {
    JumpGrid::new(Region { x0: 0.0, x1: w as f64, y0: 0.0, y1: h as f64 }, w, h)
}

#[test]
fn labels_go_in_reading_order_from_corner_to_corner() {
    let g = whole(100, 50);
    let pts: Vec<_> = g.points().collect();
    assert_eq!(pts.len(), (CELLS + 1) * (CELLS + 1));
    assert_eq!(pts.iter().map(|p| p.0).collect::<String>(), LABELS);
    assert_eq!(pts[0].1, (0.0, 0.0));
    assert_eq!(pts[CELLS].1, (100.0, 0.0), "the first row ends at the right edge");
    assert_eq!(pts[CELLS + 1].1, (0.0, 10.0), "the second row starts one cell down");
    assert_eq!(pts.last().unwrap().1, (100.0, 50.0));
    // either case picks the same point; characters that are not labels pick nothing
    assert_eq!(g.point('B'), g.point('b'));
    assert!(g.pick('#').is_none() && g.pick('!').is_none());
}

#[test]
fn a_pick_narrows_the_grid_to_the_cells_around_it_on_the_slice() {
    let g = whole(100, 50);
    // 'o': third column, third row = (40, 20); the next grid is one cell (20 × 10) either side
    let (p, next) = g.pick('o').unwrap();
    assert_eq!(p, (40.0, 20.0));
    assert_eq!(next.region, Region { x0: 20.0, x1: 60.0, y0: 10.0, y1: 30.0 });
    // a corner: the half off the slice is cut off
    let (_, next) = g.pick('a').unwrap();
    assert_eq!(next.region, Region { x0: 0.0, x1: 20.0, y0: 0.0, y1: 10.0 });
    // a region partly off the slice (a zoomed, letterboxed view) is clipped to it
    let g = JumpGrid::new(Region { x0: -10.0, x1: 110.0, y0: 5.0, y1: 45.0 }, 100, 50);
    assert_eq!(g.region, Region { x0: 0.0, x1: 100.0, y0: 5.0, y1: 45.0 });
}

#[test]
fn a_point_is_in_the_voxel_it_falls_on_and_the_far_edges_are_the_last_voxels() {
    let g = whole(100, 50);
    assert_eq!(g.voxel((0.0, 0.0)), (0, 0));
    assert_eq!(g.voxel((40.0, 20.0)), (40, 20));
    assert_eq!(g.voxel((39.99, 20.5)), (39, 20));
    assert_eq!(g.voxel((100.0, 50.0)), (99, 49));
}

#[test]
fn repeated_picks_reach_every_voxel_exactly_in_a_few_keys() {
    // picking the label nearest the target voxel's centre each time, and stopping (Enter) once the cursor is on
    // it: every voxel of a 256×192 slice is reached exactly, in at most 6 keys
    let (w, h) = (256, 192);
    let mut worst = 0;
    for target in (0..w).flat_map(|x| (0..h).map(move |y| (x, y))) {
        let (tx, ty) = (target.0 as f64 + 0.5, target.1 as f64 + 0.5);
        let mut g = whole(w, h);
        let mut keys = 0;
        loop {
            let (c, _) = g
                .points()
                .min_by(|a, b| {
                    let d = |p: (f64, f64)| (p.0 - tx).powi(2) + (p.1 - ty).powi(2);
                    d(a.1).total_cmp(&d(b.1))
                })
                .unwrap();
            let (p, next) = g.pick(c).unwrap();
            keys += 1;
            if g.voxel(p) == target {
                break;
            }
            assert!(!next.done(), "{target:?}: jump mode ended at {:?} after {keys} keys", g.voxel(p));
            g = next;
        }
        worst = worst.max(keys);
    }
    assert!(worst <= 6, "{worst} keys");
}

/// The grids after picking `labels` in turn, starting from the whole `w`×`h` slice.
fn grids(w: usize, h: usize, labels: &str) -> Vec<JumpGrid> {
    let mut gs = vec![whole(w, h)];
    for c in labels.chars() {
        let next = gs.last().unwrap().pick(c).unwrap().1;
        gs.push(next);
    }
    gs
}

/// The grid lies in the view (zoom `z` centred on `c`).
fn in_view(f: &Frame, (z, c): (f64, (f64, f64)), g: &JumpGrid) -> bool {
    let r = f.region(z, c);
    let e = 1e-9;
    g.region.x0 >= r.x0 - e && g.region.x1 <= r.x1 + e && g.region.y0 >= r.y0 - e && g.region.y1 <= r.y1 + e
}

// a 60×40-cell pane of 8×16 px cells, showing a 256×256 slice of 1 mm voxels; labels 14×20 px (an 8 px font)
const PANE: Frame = Frame { w: 256, h: 256, sx: 1.0, sy: 1.0, cw: 480, ch: 640, pa: 1.0 };
const LABEL: (f64, f64) = (14.0, 20.0);
const FIT: (f64, (f64, f64)) = (1.0, (128.0, 128.0));

#[test]
fn the_view_stays_put_while_the_labels_have_room_then_magnifies_every_other_pick() {
    let gs = grids(256, 256, "oooo");
    let at = |k: usize| view(&PANE, FIT.0, FIT.1, gs[..=k].iter().copied(), LABEL);
    assert_eq!(at(0), FIT, "the first grid");
    assert_eq!(at(1), FIT, "the first pick: labels still ~38 px apart");
    let v2 = at(2);
    assert!(v2.0 > 1.0, "the second pick: labels would be ~15 px apart, so it magnifies");
    // until the grid spans FILL of the view (here the width is what limits)
    let (ex, _) = PANE.extent(v2.0);
    assert!((gs[2].region.width() / ex - FILL).abs() < 1e-9);
    assert_eq!(at(3), v2, "the third pick: room again at that zoom");
    assert!(at(4).0 > v2.0, "the fourth pick magnifies again");
    for (k, g) in gs.iter().enumerate() {
        assert!(in_view(&PANE, at(k), g), "pick {k}: the grid is in view");
    }
}

#[test]
fn magnifying_zooms_about_the_pick_and_moves_only_as_far_as_it_must() {
    // a 40-voxel grid a little left of and above the middle: its labels are 15 px apart at zoom 1, so it magnifies,
    // and there is room to keep its centre where it was on screen
    let g = JumpGrid::new(Region { x0: 100.0, x1: 140.0, y0: 100.0, y1: 140.0 }, 256, 256);
    let before = PANE.region(FIT.0, FIT.1);
    let (z, c) = view(&PANE, FIT.0, FIT.1, [whole(256, 256), g], LABEL);
    assert!(z > 1.0);
    let after = PANE.region(z, c);
    let p = g.region.center();
    let (a, b) = (before.pixel_of(480, 640, p.0, p.1), after.pixel_of(480, 640, p.0, p.1));
    assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} -> {b:?}");
    // further out, the grid can't stay put and fill the view: it moves until it is just in view, no further
    let e = 1e-6;
    for labels in ["oo", "aa", "99", "f9", "a5aa", "3h"] {
        let gs = grids(256, 256, labels);
        let g = gs.last().unwrap().region;
        let v = view(&PANE, FIT.0, FIT.1, gs.iter().copied(), LABEL);
        let r = PANE.region(v.0, v.1);
        assert!(in_view(&PANE, v, gs.last().unwrap()), "{labels}: {r:?}");
        assert!(r.x0 >= -e && r.y0 >= -e && r.x1 <= 256.0 + e && r.y1 <= 256.0 + e, "{labels}: on the slice {r:?}");
        let touches = |lo: f64, hi: f64, a: f64, b: f64, n: f64| {
            (lo - a).abs() < e || (hi - b).abs() < e || a.abs() < e || (b - n).abs() < e
        };
        if v.0 > 1.0 {
            assert!(touches(g.x0, g.x1, r.x0, r.x1, 256.0) || touches(g.y0, g.y1, r.y0, r.y1, 256.0), "{labels}");
        }
    }
}

#[test]
fn the_view_starts_from_the_zoom_it_had() {
    // already zoomed in (the zoom view): a pick with room keeps that zoom and centre
    let gs = grids(256, 256, "o");
    let start = (4.0, (100.0, 90.0));
    assert_eq!(view(&PANE, start.0, start.1, gs.iter().copied(), LABEL), start);
    // a 24×28 slice on the same pane: its first pick has room
    let f = Frame { w: 24, h: 28, ..PANE };
    let gs = grids(24, 28, "o");
    assert_eq!(view(&f, 1.0, (12.0, 14.0), gs.iter().copied(), LABEL), (1.0, (12.0, 14.0)));
    // never past the most zoom the view allows
    let tiny = vec![whole(256, 256), JumpGrid::new(Region { x0: 10.0, x1: 10.5, y0: 10.0, y1: 10.5 }, 256, 256)];
    assert_eq!(view(&PANE, FIT.0, FIT.1, tiny, LABEL).0, PANE.max_zoom());
}

#[test]
fn the_grid_and_its_labels_are_drawn_into_images() {
    let s = Slice { w: 100, h: 100, sx: 1.0, sy: 1.0, px: vec![0.5; 100 * 100] };
    let region = Region { x0: 0.0, x1: 100.0, y0: 0.0, y1: 100.0 };
    let look = Look { window: Window { lo: 0.0, hi: 1.0 }, cmap: Colormap::Gray, smooth: false };
    let canvas = (200, 200);
    let plain = paint_with(&s, canvas, region, look, Marks::default(), None, 10);
    let g = whole(100, 100);
    let marks = Marks { jump: Some(JumpMark { grid: g, labels: true }), ..Marks::default() };
    let img = paint_with(&s, canvas, region, look, marks, None, 10);
    let box_c = Colormap::Gray.box_color();
    // the middle of a cell is untouched
    assert_eq!(img.get_pixel(60, 60), plain.get_pixel(60, 60));
    // a grid line (x = 40 voxels = 80 px) is tinted towards the box colour
    let line = img.get_pixel(80, 100).0;
    assert_ne!(line, plain.get_pixel(80, 100).0);
    assert!(line[0] > line[2], "amber-ish: {line:?}");
    // label 'o' sits on (40, 40) voxels = (80, 80) px: a box-coloured backdrop with dark ink inside it
    let around: Vec<[u8; 3]> =
        (74..=86u32).flat_map(|y| (74..=86u32).map(move |x| (x, y))).map(|(x, y)| img.get_pixel(x, y).0).collect();
    assert!(around.contains(&box_c));
    assert!(around.contains(&[0, 0, 0]));
    // labels at the corners are pulled onto the canvas
    assert_eq!(img.get_pixel(0, 0).0, box_c);
    assert_eq!(img.get_pixel(199, 199).0, box_c);
}

#[test]
fn beside_the_magnifier_only_the_grid_outline_is_drawn() {
    let s = Slice { w: 100, h: 100, sx: 1.0, sy: 1.0, px: vec![0.5; 100 * 100] };
    let region = Region { x0: 0.0, x1: 100.0, y0: 0.0, y1: 100.0 };
    let look = Look { window: Window { lo: 0.0, hi: 1.0 }, cmap: Colormap::Gray, smooth: false };
    let canvas = (200, 200);
    let plain = paint_with(&s, canvas, region, look, Marks::default(), None, 10);
    // the grid over voxels 20..60 = pixels 40..120
    let g = JumpGrid::new(Region { x0: 20.0, x1: 60.0, y0: 20.0, y1: 60.0 }, 100, 100);
    let marks = Marks { jump: Some(JumpMark { grid: g, labels: false }), ..Marks::default() };
    let img = paint_with(&s, canvas, region, look, marks, None, 10);
    // its edge is boxed; inside, no grid lines (x = 28 voxels = 56 px) and no labels: the image as it was
    assert_ne!(img.get_pixel(40, 80).0, plain.get_pixel(40, 80).0);
    for (x, y) in [(56, 80), (80, 80), (56, 56)] {
        assert_eq!(img.get_pixel(x, y), plain.get_pixel(x, y), "({x}, {y})");
    }
    assert!(!img.pixels().any(|p| p.0 == [0, 0, 0]), "no label ink");
}

#[test]
fn the_magnifier_starts_framed_on_the_first_grid() {
    // the whole slice: fitted, as no zoom shows more of it
    assert_eq!(framing(&PANE, &whole(256, 256)), (1.0, (128.0, 128.0)));
    // part of it (the zoom view's first grid): centred on it, spanning FILL of the view
    let g = JumpGrid::new(Region { x0: 40.0, x1: 104.0, y0: 100.0, y1: 164.0 }, 256, 256);
    let (z, c) = framing(&PANE, &g);
    assert_eq!(c, (72.0, 132.0));
    assert!((g.region.width() / PANE.extent(z).0 - FILL).abs() < 1e-9);
}
