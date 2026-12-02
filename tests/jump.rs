//! Jump mode's grid: labels, picking, narrowing, magnifying, and how it is drawn into images.

use voxbox::render::cmap::{Colormap, Window};
use voxbox::render::gfx::{Look, Marks, paint_with};
use voxbox::render::jump::{CELLS, FILL, JumpGrid, LABELS, magnify};
use voxbox::render::slice::Slice;
use voxbox::render::view::{Frame, Region};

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

#[test]
fn the_view_magnifies_only_once_the_grid_is_too_small_to_label() {
    // 100×50 voxels of 1 mm on a 200×100 canvas: the whole slice fits exactly at zoom 1
    let f = Frame { w: 100, h: 50, sx: 1.0, sy: 1.0, cw: 200, ch: 100, pa: 1.0 };
    let g = whole(100, 50);
    assert_eq!(magnify(&f, 1.0, &g), None, "the first grid covers the whole view");
    let (_, next) = g.pick('o').unwrap();
    let (z, c) = magnify(&f, 1.0, &next).unwrap();
    assert_eq!(c, (40.0, 20.0), "centred on the pick");
    // the grid then spans FILL of the view
    let (ex, _) = f.extent(z);
    assert!((next.region.width() / ex - FILL).abs() < 1e-9);
    // already zoomed in further than that: left alone
    assert_eq!(magnify(&f, z * 2.0, &next), None);
    // never past the most zoom the view allows
    let tiny = JumpGrid::new(Region { x0: 10.0, x1: 10.5, y0: 10.0, y1: 10.5 }, 100, 50);
    assert_eq!(magnify(&f, 1.0, &tiny).unwrap().0, f.max_zoom());
}

#[test]
fn the_grid_and_its_labels_are_drawn_into_images() {
    let s = Slice { w: 100, h: 100, sx: 1.0, sy: 1.0, px: vec![0.5; 100 * 100] };
    let region = Region { x0: 0.0, x1: 100.0, y0: 0.0, y1: 100.0 };
    let look = Look { window: Window { lo: 0.0, hi: 1.0 }, cmap: Colormap::Gray, smooth: false };
    let canvas = (200, 200);
    let plain = paint_with(&s, canvas, region, look, Marks::default(), None, 10);
    let g = whole(100, 100);
    let marks = Marks { jump: Some(g), ..Marks::default() };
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
