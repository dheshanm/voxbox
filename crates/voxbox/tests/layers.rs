//! Layers over the base image: sampling through world coordinates, compositing, labels, and the app around them.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};

use voxbox_core::app::{App, Meta, Purpose, Tab};
use voxbox_core::load::{Loading, Msg};
use voxbox_core::render::Plane;
use voxbox_core::render::cmap::{ColorMode, Colormap, Window};
use voxbox_core::render::gfx::{Look, Marks, paint, paint_with};
use voxbox_core::render::layer::{
    BaseStyle, Kind, Layer, LayerSpec, LayerT, Layers, Lut, Overlay, Style, label_id, sample_at,
};
use voxbox_core::render::slice;
use voxbox_core::render::view::Region;
use voxbox_core::vol::orient::Affine;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

fn open(p: &Path) -> Box<Volume> {
    Box::new(Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap())
}

fn write(
    dir: &Path,
    name: &str,
    dims: [usize; 3],
    dt: DType,
    a: Affine,
    f: impl Fn(usize, usize, usize) -> f64,
) -> Box<Volume> {
    let s = Spec::new([dims[0], dims[1], dims[2], 1], dt, a);
    open(&synth::write(&dir.join(name), &s, |x, y, z, _| f(x, y, z)).unwrap())
}

/// The test phantom (as in tests/render.rs), x stored right-to-left.
fn phantom(dir: &Path, name: &str, sx: f64) -> Box<Volume> {
    let s = Spec::new([24, 28, 26, 1], DType::I16, synth::diag([24, 28, 26], [sx, 7.0, 6.5]));
    open(&synth::write_phantom(&dir.join(name), &s).unwrap())
}

/// A label value for voxel (i, j, k): blocks of 4 voxels, labels 1..=6, and 0 (background) where i < 2.
fn block_label(i: usize, j: usize, k: usize) -> f64 {
    if i < 2 { 0.0 } else { (1 + (i / 4 + 2 * (j / 4) + 3 * (k / 4)) % 6) as f64 }
}

fn overlay<'a>(
    base: &'a Volume,
    layers: &'a [Layer],
    plane: Plane,
    cursor: [usize; 3],
    rad: bool,
    smooth: bool,
) -> Overlay<'a> {
    Overlay {
        base,
        layers,
        base_style: BaseStyle::default(),
        plane,
        cursor,
        t: 0,
        radiological: rad,
        smooth,
        solo: false,
    }
}

/// The base slice painted alone and with `layers` over it, over `region` on a `cw`×`ch` canvas.
#[allow(clippy::too_many_arguments)]
fn both(
    base: &Volume,
    layers: &[Layer],
    plane: Plane,
    cursor: [usize; 3],
    rad: bool,
    smooth: bool,
    region: Region,
    canvas: (usize, usize),
) -> (image::RgbImage, image::RgbImage) {
    let s = slice::extract(base, plane, cursor, 0, rad);
    let win = Window { lo: base.range.0, hi: base.range.1 };
    let plain = paint(&s, canvas, region, win, Colormap::Gray, smooth, None, None, 10);
    let o = overlay(base, layers, plane, cursor, rad, smooth);
    let look = Look { window: win, cmap: Colormap::Gray, smooth };
    let layered = paint_with(&s, canvas, region, look, Marks::default(), Some(&o), 10);
    (plain, layered)
}

fn whole(base: &Volume, plane: Plane) -> Region {
    let (ax, ay) = plane.axes();
    Region { x0: 0.0, x1: base.canon.dims[ax] as f64, y0: 0.0, y1: base.canon.dims[ay] as f64 }
}

#[test]
fn a_copy_of_the_base_as_a_layer_reproduces_it_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let base = phantom(dir.path(), "base.nii", -6.0);
    // the same image, and the same anatomy stored the other way along x: both the same canonical grid
    for (name, sx) in [("copy.nii", -6.0), ("flipped.nii", 6.0)] {
        let lv = phantom(dir.path(), name, sx);
        assert!(lv.canon.same_grid(&base.canon), "{name}");
        let mut layer = Layer::scalar(lv);
        layer.style =
            Style::Scalar { window: Window { lo: base.range.0, hi: base.range.1 }, cmap: Colormap::Gray, opacity: 1.0 };
        let layers = [layer];
        let cursor = [11, 14, 13];
        for plane in Plane::ALL {
            let w = whole(&base, plane);
            // whole slice enlarged 3×, a shrunk view, and a zoomed view at a fractional offset
            let zoom = Region { x0: 2.3, x1: 9.7, y0: 1.1, y1: 8.4 };
            for (region, canvas) in
                [(w, ((w.x1 * 3.0) as usize, (w.y1 * 3.0) as usize)), (w, (13, 11)), (zoom, (61, 47))]
            {
                for rad in [false, true] {
                    for smooth in [false, true] {
                        let (plain, layered) = both(&base, &layers, plane, cursor, rad, smooth, region, canvas);
                        assert!(plain == layered, "{name} {plane:?} rad {rad} smooth {smooth} {region:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn label_layers_on_the_same_grid_colour_each_voxel_by_its_label() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([20, 20, 20], [-2.0, 2.0, 2.0]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, a, |i, j, k| (i + j + k) as f64);
    let lab = write(dir.path(), "seg.nii", [20, 20, 20], DType::I16, a, block_label);
    let lut = Lut::default();
    let mut layer = Layer::labels(lab, lut.clone());
    layer.style.set_opacity(1.0);
    let layers = [layer];
    let cursor = [7, 9, 11];
    for plane in Plane::ALL {
        for rad in [false, true] {
            let (ax, ay) = plane.axes();
            let (w, h) = (20, 20);
            let (plain, layered) = both(&base, &layers, plane, cursor, rad, false, whole(&base, plane), (w * 3, h * 3));
            for y in 0..h {
                for x in 0..w {
                    let c = plane.from_xy(base.canon.dims, cursor, x, y, rad);
                    let v = layers[0].vol.at(c, 0);
                    let (px, py) = (3 * x as u32 + 1, 3 * y as u32 + 1);
                    let want = match label_id(v) {
                        Some(id) => lut.color(id),
                        None => plain.get_pixel(px, py).0,
                    };
                    assert_eq!(layered.get_pixel(px, py).0, want, "{plane:?} rad {rad} ({x}, {y}) axes {ax} {ay}");
                }
            }
        }
    }
}

#[test]
fn a_layer_shifted_by_one_voxel_shows_shifted_by_one_voxel() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([20, 20, 20], [2.0, 2.0, 2.0]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, a, |i, j, k| (i + j + k) as f64);
    let mut shifted = a;
    shifted[0][3] += 2.0; // one voxel towards Right
    let lab = write(dir.path(), "seg.nii", [20, 20, 20], DType::I16, shifted, block_label);
    assert!(!lab.canon.same_grid(&base.canon));
    let layer = Layer::labels(lab, Lut::default());
    for c in [[0, 3, 4], [1, 3, 4], [5, 3, 4], [19, 3, 4], [10, 17, 2]] {
        let got = sample_at(&base, &layer, c, 0);
        if c[0] == 0 {
            assert!(got.is_nan(), "left of the layer");
        } else {
            assert_eq!(got as f64, block_label(c[0] - 1, c[1], c[2]), "{c:?}");
        }
    }
    // and drawn the same way: axial, 3 px per voxel, pixel at each voxel centre
    let layers = [layer];
    let cursor = [0, 0, 4];
    let (plain, layered) =
        both(&base, &layers, Plane::Axial, cursor, false, false, whole(&base, Plane::Axial), (60, 60));
    for x in 0..20 {
        let c = Plane::Axial.from_xy(base.canon.dims, cursor, x, 16, false);
        let (px, py) = (3 * x as u32 + 1, 3 * 16 + 1);
        let blended = layered.get_pixel(px, py).0 != plain.get_pixel(px, py).0;
        let has_label = x >= 1 && block_label(c[0] - 1, c[1], c[2]) > 0.0;
        assert_eq!(blended, has_label, "x {x}");
    }
}

#[test]
fn a_coarser_layer_is_looked_up_through_world_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let base =
        write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, synth::diag([20, 20, 20], [2.0; 3]), |i, _, _| i as f64);
    // 10³ voxels of 4 mm over the same field of view (centres at −18..18 mm vs −19..19)
    let coarse = synth::diag([10, 10, 10], [4.0; 3]);
    let lab = write(dir.path(), "seg.nii", [10, 10, 10], DType::U8, coarse, |i, j, k| {
        (1 + i + 10 * j + 100 * (k % 2)) as f64
    });
    let layer = Layer::labels(lab, Lut::default());
    for c in [[0, 0, 0], [1, 2, 3], [9, 10, 11], [19, 19, 19], [4, 15, 7]] {
        let w = base.canon.world(c);
        // independently: the 4 mm voxel whose cell contains w
        let idx = w.map(|x| ((x + 18.0) / 4.0 + 0.5).floor() as usize);
        let want = (1 + idx[0] + 10 * idx[1] + 100 * (idx[2] % 2)) as f32;
        assert_eq!(sample_at(&base, &layer, c, 0), want, "{c:?} at {w:?}");
    }
}

#[test]
fn nothing_is_drawn_outside_the_layer_or_the_slice() {
    let dir = tempfile::tempdir().unwrap();
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, synth::diag([20, 20, 20], [2.0; 3]), |i, j, k| {
        (i + j + k) as f64
    });
    // a small all-label layer in the middle: voxel centres −4..4 mm
    let lab = write(dir.path(), "seg.nii", [5, 5, 5], DType::U8, synth::diag([5, 5, 5], [2.0; 3]), |_, _, _| 3.0);
    let mut layer = Layer::labels(lab, Lut::default());
    layer.style.set_opacity(1.0);
    let layers = [layer];
    let cursor = [10, 10, 10];
    // letterboxed: the canvas is wider than the slice; 4 px per voxel keeps pixel centres off voxel edges
    let region = Region { x0: -5.0, x1: 25.0, y0: 0.0, y1: 20.0 };
    let (plain, layered) = both(&base, &layers, Plane::Axial, cursor, false, false, region, (120, 80));
    let mut changed = 0;
    for y in 0..80 {
        for x in 0..120 {
            let (sx, sy) = (region.x0 + (x as f64 + 0.5) / 4.0, (y as f64 + 0.5) / 4.0);
            // base voxel → world: inside the layer's cells only for display x, y in 7.5..12.5
            let inside = (7.5..12.5).contains(&sx) && (7.5..12.5).contains(&sy);
            let differs = plain.get_pixel(x, y) != layered.get_pixel(x, y);
            assert_eq!(differs, inside, "({x}, {y}) slice ({sx:.2}, {sy:.2})");
            changed += differs as usize;
        }
    }
    assert!(changed > 0);
}

#[test]
fn a_default_overlay_leaves_the_base_alone_where_it_is_zero() {
    let dir = tempfile::tempdir().unwrap();
    let base = phantom(dir.path(), "base.nii", -6.0);
    // a positive blob on a zero background, as statistical maps and masks are
    let blob = write(dir.path(), "zstat.nii", [24, 28, 26], DType::F32, base.canon.affine, |i, j, _| {
        if (8..14).contains(&i) && (10..16).contains(&j) { 4.0 + i as f64 } else { 0.0 }
    });
    let layer = Layer::scalar(blob);
    let Style::Scalar { window, .. } = layer.style else { panic!() };
    assert!(window.lo > 0.0, "the default window starts at the data, not at 0: {window:?}");
    let layers = [layer];
    let cursor = [11, 12, 13];
    let (plain, layered) =
        both(&base, &layers, Plane::Axial, cursor, false, false, whole(&base, Plane::Axial), (72, 84));
    for y in 0..28 {
        for x in 0..24 {
            let c = Plane::Axial.from_xy(base.canon.dims, cursor, x, y, false);
            let v = sample_at(&base, &layers[0], c, 0);
            let (px, py) = (3 * x as u32 + 1, 3 * y as u32 + 1);
            let same = plain.get_pixel(px, py) == layered.get_pixel(px, py);
            if v == 0.0 {
                assert!(same, "zero background must stay transparent at ({x}, {y})");
            } else if v > window.lo {
                assert!(!same, "the blob is drawn at ({x}, {y})");
            }
        }
    }
}

#[test]
fn float_stored_labels_draw_like_integer_ones() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([20, 20, 20], [2.0; 3]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, a, |i, j, k| (i * j + k) as f64);
    let int = Layer::labels(write(dir.path(), "a.nii", [20, 20, 20], DType::I16, a, block_label), Lut::default());
    let float = Layer::labels(write(dir.path(), "b.nii", [20, 20, 20], DType::F32, a, block_label), Lut::default());
    let region = whole(&base, Plane::Coronal);
    let (_, x) = both(&base, &[int], Plane::Coronal, [5, 6, 7], false, false, region, (40, 40));
    let (_, y) = both(&base, &[float], Plane::Coronal, [5, 6, 7], false, false, region, (40, 40));
    assert!(x == y);
}

#[test]
fn outlines_leave_label_interiors_transparent() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([20, 20, 20], [2.0; 3]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, a, |i, j, k| (i + j + k) as f64);
    let lab = write(dir.path(), "seg.nii", [20, 20, 20], DType::U8, a, |i, j, _| {
        if (5..15).contains(&i) && (5..15).contains(&j) { 7.0 } else { 0.0 }
    });
    let mut layer = Layer::labels(lab, Lut::default());
    if let Style::Labels { outline, opacity, .. } = &mut layer.style {
        *outline = true;
        *opacity = 1.0;
    }
    let layers = [layer];
    let (plain, layered) =
        both(&base, &layers, Plane::Axial, [10, 10, 10], false, false, whole(&base, Plane::Axial), (60, 60));
    let c = Lut::default().color(7);
    // display x 5..15 ↔ pixels 15..45; y 5..15 ↔ canonical 14..4: also pixels 15..45
    assert_eq!(layered.get_pixel(15, 30).0, c, "left edge");
    assert_eq!(layered.get_pixel(30, 30), plain.get_pixel(30, 30), "interior");
    assert_eq!(layered.get_pixel(5, 5), plain.get_pixel(5, 5), "background");
}

// ---------------------------------------------------------------------------------------------------------------
// The app around layers

fn app_with(dir: &Path) -> App {
    let mut a = App::new("base.nii".into(), ColorMode::TrueColor, 2.0);
    let mut base = phantom(dir, "base.nii", -6.0);
    base.path = "data/base.nii".into();
    a.set_volume(base);
    a
}

fn key(a: &mut App, code: KeyCode, mods: KeyModifiers) {
    a.handle_key(KeyEvent::new(code, mods));
}

fn press(a: &mut App, keys: &str) {
    for k in keys.split_whitespace() {
        let code = match k {
            "Up" => KeyCode::Up,
            "Down" => KeyCode::Down,
            "Space" => KeyCode::Char(' '),
            "Esc" => KeyCode::Esc,
            "Enter" => KeyCode::Enter,
            s => KeyCode::Char(s.chars().next().unwrap()),
        };
        key(a, code, KeyModifiers::NONE);
    }
}

/// Load `spec` the way the main loop does, synchronously.
fn load_layer(a: &mut App, spec: LayerSpec, select: bool) {
    a.add_layer(spec, select);
    for (path, id) in a.begin_layer_loads() {
        let v = Volume::open(&path, &Arc::new(AtomicU64::new(0))).map(Box::new);
        a.on_msg(match v {
            Ok(v) => Msg::LayerLoaded(id, v),
            Err(e) => Msg::LayerFailed(id, e),
        });
    }
}

fn draw(a: &App, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    (0..rows)
        .map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_panel_key_focuses_an_open_panel_before_closing_it() {
    // open a panel, go back to a pane: the panel's key reaches the panel rather than closing it
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    for (k, m) in [("L", Meta::Layers), ("i", Meta::Header)] {
        press(&mut a, k);
        assert_eq!(a.panels.meta, Some(m), "{k} opens");
        assert!(a.panels.meta_focus, "{k} focuses what it opens");
        press(&mut a, "1");
        assert_eq!(a.panels.meta, Some(m), "a pane key leaves the panel open");
        assert!(!a.panels.meta_focus);
        press(&mut a, k);
        assert_eq!(a.panels.meta, Some(m), "{k} with the focus elsewhere keeps the panel");
        assert!(a.panels.meta_focus, "{k} with the focus elsewhere focuses the panel");
        press(&mut a, k);
        assert_eq!(a.panels.meta, None, "{k} with the focus on the panel closes it");
        assert!(!a.panels.meta_focus);
    }
    // the window box counts as the layers panel's focus: `L` closes from there
    press(&mut a, "L");
    draw(&a, 140, 40);
    key(&mut a, KeyCode::Tab, KeyModifiers::NONE);
    assert!(a.win_focused());
    press(&mut a, "L");
    assert_eq!(a.panels.meta, None, "L from the window box closes the panel");
}

#[test]
fn layer_loads_do_not_disturb_the_base_file_load() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let seg = synth::write(
        &dir.path().join("seg.nii"),
        &Spec::new([24, 28, 26, 1], DType::U8, a.vol.as_ref().unwrap().canon.affine),
        |i, _, _, _| (i % 3) as f64,
    )
    .unwrap();
    // a base file is loading (n / p) while a layer finishes
    a.set_files(vec!["data/base.nii".into(), "data/other.nii".into()]);
    a.loading = Some(Loading { read: Default::default(), total: 1, started: std::time::Instant::now() });
    a.files.want = Some(1);
    a.add_layer(LayerSpec::new(seg, Kind::Labels), false);
    let started = a.begin_layer_loads();
    assert_eq!(started.len(), 1);
    let (path, id) = &started[0];
    a.on_msg(Msg::LayerLoaded(*id, open(path)));
    assert!(a.loading.is_some(), "the base load is still running");
    assert_eq!(a.files.want, Some(1), "the requested file is still waiting");
    assert_eq!(a.stack.layers.len(), 1);
    assert_eq!(a.stack.sel, 0, "command-line layers leave the base selected");
    // a failed layer is reported, not shown as the base's error
    a.add_layer(LayerSpec::new("missing.nii".into(), Kind::Scalar), false);
    let (_, id) = a.begin_layer_loads()[0].clone();
    a.on_msg(Msg::LayerFailed(id, "missing.nii: not found".into()));
    assert!(a.error.is_none() && a.stack.error.is_some());
    // switching files keeps the layers
    a.loading = None;
    let (_, base_id) = a.begin_load().unwrap();
    assert!(a.vol.is_none());
    a.on_msg(Msg::Loaded(base_id, phantom(dir.path(), "other.nii", 6.0)));
    assert!(a.vol.is_some());
    assert_eq!(a.stack.layers.len(), 1);
}

#[test]
fn footer_label_matches_what_is_drawn_under_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let lut_path = dir.path().join("lut.txt");
    std::fs::write(&lut_path, "0 Unknown 0 0 0 0\n1 Left-Thing 255 0 0 0\n2 Right-Thing 0 255 0 0\n").unwrap();
    // on a coarser, shifted grid
    let aff = synth::diag([12, 14, 13], [12.0, 14.0, 13.0]);
    let seg = synth::write(&dir.path().join("aseg.nii"), &Spec::new([12, 14, 13, 1], DType::U8, aff), |i, j, _, _| {
        ((i + j) % 4) as f64
    })
    .unwrap();
    let mut spec = LayerSpec::new(seg, Kind::Labels);
    spec.lut = Some(lut_path);
    load_layer(&mut a, spec, false);
    assert!(a.stack.error.is_none(), "{:?}", a.stack.error);
    let base = a.vol.as_ref().unwrap();
    let l = &a.stack.layers.list()[0];
    let mut seen = std::collections::BTreeSet::new();
    for c in [[2, 3, 4], [11, 14, 13], [20, 5, 9], [5, 20, 20], [23, 27, 25]] {
        a.nav.cursor = c;
        let v = sample_at(base, l, c, 0);
        let footer = draw(&a, 200, 40).lines().last().unwrap().to_string();
        let want = match label_id(v) {
            // a swatch in the label's colour before it
            Some(1) => "aseg ██ 1 Left-Thing".to_string(),
            Some(2) => "aseg ██ 2 Right-Thing".to_string(),
            Some(id) => format!("aseg ██ #{id}"),
            None => "aseg —".to_string(),
        };
        assert!(footer.contains(&want), "{c:?}: {footer}");
        seen.insert(want);
        // and the pixel drawn at that voxel's centre has that label's colour (or none)
        let plane = Plane::Axial;
        let s = slice::extract(base, plane, c, 0, false);
        let o = Overlay {
            base,
            layers: a.stack.layers.list(),
            base_style: a.stack.layers.base(),
            plane,
            cursor: c,
            t: 0,
            radiological: false,
            smooth: false,
            solo: false,
        };
        let (cx, cy) = plane.cursor_xy(base.canon.dims, c, false);
        let w = Window { lo: base.range.0, hi: base.range.1 };
        let look = Look { window: w, cmap: Colormap::Gray, smooth: false };
        let reg = whole(base, plane);
        let canvas = (s.w * 3, s.h * 3);
        let img = paint_with(&s, canvas, reg, look, Marks::default(), Some(&o), 10);
        let plain = paint(&s, canvas, reg, w, Colormap::Gray, false, None, None, 10);
        let (px, py) = (3 * cx as u32 + 1, 3 * cy as u32 + 1);
        assert_eq!(img.get_pixel(px, py) != plain.get_pixel(px, py), label_id(v).is_some(), "{c:?}");
    }
    assert!(seen.len() >= 2, "{seen:?}");
}

#[test]
fn display_keys_act_on_the_selected_layer() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let z = synth::write(&dir.path().join("zstat.nii"), &Spec::new([24, 28, 26, 1], DType::F32, aff), |i, _, _, _| {
        i as f64
    })
    .unwrap();
    let seg = synth::write(&dir.path().join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, _, _, _| {
        (i % 3) as f64
    })
    .unwrap();
    load_layer(&mut a, LayerSpec::parse(&format!("{}:lo=2,hi=10", z.display()), Kind::Scalar).unwrap(), false);
    load_layer(&mut a, LayerSpec::new(seg, Kind::Auto), false);
    assert!(a.stack.layers.list()[1].style.is_labels(), "integer image named seg: labels");
    let base_win = a.display.window;
    // base selected: w changes the base
    press(&mut a, "w");
    assert_ne!(a.display.window, base_win);
    let base_win = a.display.window;
    // L opens the panel focused; ↓ selects the overlay; w and c now change it, not the base
    press(&mut a, "L");
    assert_eq!(a.panels.meta, Some(Meta::Layers));
    press(&mut a, "Down");
    assert_eq!(a.stack.sel, 1);
    let generation = a.stack.layers.generation();
    press(&mut a, "w c");
    assert_eq!(a.display.window, base_win);
    assert_eq!(a.display.cmap, Colormap::Gray);
    let Style::Scalar { window, cmap, .. } = a.stack.layers.list()[0].style else { panic!() };
    assert!(window.width() < 8.0 && cmap != Colormap::Hot, "{window:?} {cmap:?}");
    assert!(a.stack.layers.generation() > generation, "changes redraw");
    assert!(draw(&a, 200, 40).lines().next().unwrap().contains("‹zstat.nii›"));
    press(&mut a, "r");
    let Style::Scalar { window, .. } = a.stack.layers.list()[0].style else { panic!() };
    assert_eq!((window.lo, window.hi), a.stack.layers.list()[0].vol.overlay_range(0));
    // a label layer: w / c do nothing; e toggles the outline; + - opacity
    press(&mut a, "Down");
    assert_eq!(a.stack.sel, 2);
    press(&mut a, "w c e -");
    let Style::Labels { outline, opacity, .. } = a.stack.layers.list()[1].style else { panic!() };
    assert!(outline);
    assert!((opacity - 0.5).abs() < 1e-6);
    // Space and v hide it; V shows/hides all
    press(&mut a, "Space");
    assert!(!a.stack.layers.list()[1].visible);
    press(&mut a, "v");
    assert!(a.stack.layers.list()[1].visible);
    press(&mut a, "V");
    assert!(a.stack.layers.list().iter().all(|l| !l.visible));
    press(&mut a, "V");
    assert!(a.stack.layers.list().iter().all(|l| l.visible));
    // ⇧↑ moves it under the scalar layer; d removes it
    key(&mut a, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(a.stack.sel, 1);
    assert!(a.stack.layers.list()[0].style.is_labels());
    press(&mut a, "d");
    assert_eq!(a.stack.layers.len(), 1);
    assert!(!a.stack.layers.list()[0].style.is_labels());
    // the panel lists base and layers
    let text = draw(&a, 200, 40);
    assert!(text.contains("base") && text.contains("zstat.nii"), "{text}");
}

#[test]
fn adding_a_layer_from_the_picker_never_changes_the_file_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let aff = a.vol.as_ref().unwrap().canon.affine;
    std::fs::create_dir_all(dir.path().join("masks")).unwrap();
    for n in ["m1.nii", "m2.nii"] {
        let spec = Spec::new([24, 28, 26, 1], DType::U8, aff);
        synth::write(&dir.path().join("masks").join(n), &spec, |i, _, _, _| (i > 10) as u8 as f64).unwrap();
    }
    a.set_files(vec!["data/base.nii".into(), "data/b.nii".into()]);
    a.files.want = None;
    let files = a.files.list.clone();
    press(&mut a, "L a");
    assert_eq!(a.files.picker.as_ref().unwrap().purpose, Purpose::AddLayer);
    // a glob: what it finds is listed in the picker only
    for c in dir.path().join("masks/*.nii").display().to_string().chars() {
        key(&mut a, KeyCode::Char(c), KeyModifiers::NONE);
    }
    press(&mut a, "Enter");
    let q = a.req.expand.take().unwrap();
    a.on_expanded(voxbox_core::files::expand(&q));
    assert_eq!(a.files.list, files);
    assert_eq!((a.files.idx, a.files.want), (0, None));
    assert_eq!(a.picker_files().len(), 2);
    assert_eq!(a.files.picker.as_ref().unwrap().tab, Tab::Files);
    // Enter adds the selected one as a layer (and selects it once loaded)
    press(&mut a, "Enter");
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, files);
    assert_eq!(a.files.want, None);
    for (path, id) in a.begin_layer_loads() {
        a.on_msg(Msg::LayerLoaded(id, open(&path)));
    }
    assert_eq!(a.stack.layers.len(), 1);
    assert_eq!(a.stack.sel, 1);
}

#[test]
fn toggling_a_layer_redraws_the_images() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let seg = synth::write(&dir.path().join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, j, _, _| {
        ((i / 3 + j / 3) % 4) as f64
    })
    .unwrap();
    let images = |a: &App| -> Vec<String> {
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer();
        let mut v = Vec::new();
        for y in 0..40 {
            for x in 0..120 {
                let s = buf[(x, y)].symbol();
                if s.contains("]1337;File=") {
                    v.push(s.to_string());
                }
            }
        }
        v
    };
    let before = images(&a);
    load_layer(&mut a, LayerSpec::new(seg, Kind::Labels), false);
    let with = images(&a);
    assert_eq!(with.len(), 3);
    assert_ne!(before, with, "the layer is drawn");
    assert_eq!(images(&a), with, "an unchanged frame draws the same images");
    // (images redrawn in place carry no erase prefix, so compare with in-place frames only)
    press(&mut a, "V");
    let hidden = images(&a);
    assert_ne!(hidden, with, "layer hidden");
    press(&mut a, "V");
    assert_eq!(images(&a), with, "shown again");
    // v with the base selected hides the base itself (the layer stays)
    press(&mut a, "v");
    assert!(!a.stack.layers.base().visible);
    let base_hidden = images(&a);
    assert_ne!(base_hidden, with);
    assert_ne!(base_hidden, hidden);
    press(&mut a, "v");
    assert_eq!(images(&a), with);
}

#[test]
fn layer_specs_parse_options() {
    let s = LayerSpec::parse("z.nii.gz:cmap=viridis,lo=-2,hi=8,opacity=70,vol=3", Kind::Scalar).unwrap();
    assert_eq!(s.path, Path::new("z.nii.gz"));
    assert_eq!(s.cmap, Some(Colormap::Viridis));
    assert_eq!(s.window, Some((-2.0, 8.0)));
    assert_eq!(s.opacity, Some(0.7));
    assert_eq!(s.vol, Some(3));
    let l = LayerSpec::parse("aseg.nii:lut=/x/FreeSurferColorLUT.txt,outline", Kind::Labels).unwrap();
    assert!(l.outline);
    assert_eq!(l.lut.as_deref(), Some(Path::new("/x/FreeSurferColorLUT.txt")));
    // no options: the whole thing is the path, colons and all
    assert_eq!(LayerSpec::parse("C:/data/z.nii", Kind::Scalar).unwrap().path, Path::new("C:/data/z.nii"));
    assert_eq!(LayerSpec::parse("z.nii", Kind::Scalar).unwrap(), LayerSpec::new("z.nii".into(), Kind::Scalar));
    // typos are errors, not file names
    assert!(LayerSpec::parse("z.nii:cmap=nope", Kind::Scalar).is_err());
    assert!(LayerSpec::parse("z.nii:lut=x.txt", Kind::Scalar).is_err());
    assert!(LayerSpec::parse("z.nii:opacity=lots", Kind::Labels).is_err());
}

/// An MGH file: `dims` (x, y, z, frames), MGH type `ty`, LIA 1 mm geometry centred at `c_ras`, values `f(i)`.
fn mgh_bytes(dims: [i32; 4], ty: i32, c_ras: [f32; 3], f: impl Fn(usize) -> f64) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [1, dims[0], dims[1], dims[2], dims[3], ty, 0] {
        b.extend(i32::to_be_bytes(v));
    }
    b.extend(1i16.to_be_bytes());
    // sizes, then direction cosines of the x, y, z voxel axes (LIA), then c_ras
    for v in [1.0f32, 1.0, 1.0, -1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0] {
        b.extend(v.to_be_bytes());
    }
    for v in c_ras {
        b.extend(v.to_be_bytes());
    }
    b.resize(284, 0);
    let n: usize = dims.iter().map(|&d| d as usize).product();
    for i in 0..n {
        match ty {
            0 => b.push(f(i) as u8),
            3 => b.extend((f(i) as f32).to_be_bytes()),
            4 => b.extend((f(i) as i16).to_be_bytes()),
            _ => b.extend((f(i) as i32).to_be_bytes()),
        }
    }
    // a tail (TR, flip angle, TE, TI, FoV): ignored
    b.extend([0u8; 20]);
    b
}

#[test]
fn freesurfer_mgz_and_mgh_files_open() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let raw = mgh_bytes([4, 5, 6, 1], 0, [10.0, 20.0, 30.0], |i| (i % 7) as f64);
    let p = dir.path().join("aseg.mgz");
    let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&p).unwrap(), flate2::Compression::fast());
    gz.write_all(&raw).unwrap();
    gz.finish().unwrap();
    let v = open(&p);
    assert_eq!(v.hdr.source, voxbox_core::vol::Source::Mgh);
    assert_eq!(v.hdr.format_name(), "MGH");
    assert_eq!(v.canon.code(), "LIA");
    assert_eq!(v.canon.spacing, [1.0; 3]);
    // vox2ras puts voxel dims/2 = (2, 2.5, 3) at c_ras: voxel 0 is at c_ras − M·(2, 2.5, 3) = (12, 17, 32.5)
    let c0 = v.canon.from_voxel([0, 0, 0]);
    assert_eq!(v.canon.world(c0), [12.0, 17.0, 32.5]);
    for (i, j, k) in [(0, 0, 0), (3, 4, 5), (1, 2, 3)] {
        let idx = i + 4 * (j + 5 * k);
        assert_eq!(v.at(v.canon.from_voxel([i, j, k]), 0), (idx % 7) as f32);
    }
    assert!(voxbox_core::files::is_image(&p));
    assert_eq!(voxbox_core::vol::sidecar::stem(&p).as_deref(), Some("aseg"));
    // plain .mgh, 4D float32
    let p = dir.path().join("bold.mgh");
    std::fs::write(&p, mgh_bytes([3, 3, 3, 4], 3, [0.0; 3], |i| i as f64 * 0.5)).unwrap();
    let v = open(&p);
    assert_eq!((v.nt, v.dtype), (4, DType::F32));
    assert_eq!(v.at(v.canon.from_voxel([2, 2, 2]), 3), (26 + 27 * 3) as f32 * 0.5);
    // truncated data is an error, not a crash
    let p = dir.path().join("short.mgh");
    std::fs::write(&p, &mgh_bytes([3, 3, 3, 1], 4, [0.0; 3], |i| i as f64)[..300]).unwrap();
    assert!(Volume::open(&p, &Arc::new(AtomicU64::new(0))).is_err());
}

#[test]
fn off_grid_layers_are_not_mirrored_in_any_plane_or_convention() {
    let dir = tempfile::tempdir().unwrap();
    // base stored right-to-left (flipped x), layer shifted by one voxel and asymmetric left/right (0 where i < 2)
    let a = synth::diag([20, 18, 16], [-2.0, 2.0, 2.0]);
    let base = write(dir.path(), "t1.nii", [20, 18, 16], DType::I16, a, |i, j, k| (100 + i + j + k) as f64);
    let mut shifted = synth::diag([20, 18, 16], [2.0, 2.0, 2.0]);
    shifted[0][3] += 2.0;
    let lab = write(dir.path(), "seg.nii", [20, 18, 16], DType::U8, shifted, block_label);
    assert!(!lab.canon.same_grid(&base.canon));
    let layers = [Layer::labels(lab, Lut::default())];
    let cursor = [7, 8, 9];
    let mut seen = [0usize; 2];
    for plane in Plane::ALL {
        let (ax, ay) = plane.axes();
        let (w, h) = (base.canon.dims[ax], base.canon.dims[ay]);
        for rad in [false, true] {
            // the whole slice, and letterboxed (integer offset keeps pixel centres on voxel centres)
            for x0 in [0.0, -3.0] {
                let region = Region { x0, x1: w as f64 - x0, y0: 0.0, y1: h as f64 };
                let canvas = ((region.width() * 3.0) as usize, h * 3);
                let (plain, layered) = both(&base, &layers, plane, cursor, rad, false, region, canvas);
                for y in 0..h {
                    for x in 0..w {
                        let c = plane.from_xy(base.canon.dims, cursor, x, y, rad);
                        let want = label_id(sample_at(&base, &layers[0], c, 0)).is_some();
                        let (px, py) = ((3.0 * (x as f64 - x0)) as u32 + 1, 3 * y as u32 + 1);
                        let got = plain.get_pixel(px, py) != layered.get_pixel(px, py);
                        assert_eq!(got, want, "{plane:?} rad {rad} x0 {x0} display ({x}, {y}) canonical {c:?}");
                        seen[want as usize] += 1;
                    }
                }
            }
        }
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
}

#[test]
fn a_default_signed_map_leaves_its_negative_tail_transparent() {
    let dir = tempfile::tempdir().unwrap();
    let base = phantom(dir.path(), "base.nii", -6.0);
    // a dense signed z-map inside the head, zero outside (as FSL writes them)
    let z = write(dir.path(), "zstat1.nii", [24, 28, 26], DType::F32, base.canon.affine, |i, j, k| {
        let inside = (3..21).contains(&i) && (3..25).contains(&j) && (3..23).contains(&k);
        if inside { ((i as f64 - 12.0) * 0.7).sin() * 4.0 + (j as f64 - 14.0) * 0.1 } else { 0.0 }
    });
    let layer = Layer::scalar(z);
    let Style::Scalar { window, .. } = layer.style else { panic!() };
    assert!(window.lo > 0.0, "{window:?}");
    let layers = [layer];
    let cursor = [11, 14, 13];
    let (plain, layered) =
        both(&base, &layers, Plane::Axial, cursor, false, false, whole(&base, Plane::Axial), (72, 84));
    let mut drawn = 0;
    for y in 0..28 {
        for x in 0..24 {
            let c = Plane::Axial.from_xy(base.canon.dims, cursor, x, y, false);
            let v = sample_at(&base, &layers[0], c, 0);
            let (px, py) = (3 * x as u32 + 1, 3 * y as u32 + 1);
            let same = plain.get_pixel(px, py) == layered.get_pixel(px, py);
            if v <= 0.0 {
                assert!(same, "negative or zero at ({x}, {y}) = {v} must stay transparent");
            } else if v > window.lo {
                drawn += !same as usize;
            }
        }
    }
    assert!(drawn > 10, "{drawn}");
}

/// `both`, with the base drawn as `bs` among the layers.
fn styled(
    base: &Volume,
    layers: &[Layer],
    bs: BaseStyle,
    region: Region,
    canvas: (usize, usize),
) -> (image::RgbImage, image::RgbImage) {
    let cursor = [10, 10, 10];
    let s = slice::extract(base, Plane::Axial, cursor, 0, false);
    let win = Window { lo: base.range.0, hi: base.range.1 };
    let plain = paint(&s, canvas, region, win, Colormap::Gray, false, None, None, 10);
    let o = Overlay {
        base,
        layers,
        base_style: bs,
        plane: Plane::Axial,
        cursor,
        t: 0,
        radiological: false,
        smooth: false,
        solo: false,
    };
    let look = Look { window: win, cmap: Colormap::Gray, smooth: false };
    (plain, paint_with(&s, canvas, region, look, Marks::default(), Some(&o), 10))
}

#[test]
fn the_base_can_be_hidden_faded_and_drawn_over_layers() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([20, 20, 20], [2.0; 3]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, a, |i, j, k| (50 + i * 5 + j + k) as f64);
    // label 7 in the left half of the slice (display x < 10), nothing on the right
    let lab = write(dir.path(), "seg.nii", [20, 20, 20], DType::U8, a, |i, _, _| if i < 10 { 7.0 } else { 0.0 });
    let mut layer = Layer::labels(lab, Lut::default());
    layer.style.set_opacity(1.0);
    let c7 = Lut::default().color(7);
    let layers = [layer];
    let region = Region { x0: -2.0, x1: 22.0, y0: 0.0, y1: 20.0 };
    let canvas = (72, 60);
    let (left, right, pad) = ((10, 30), (50, 30), (2, 30));
    let fade = |p: [u8; 3], c: [u8; 3], a: f32| -> [u8; 3] {
        std::array::from_fn(|i| (p[i] as f32 * (1.0 - a) + c[i] as f32 * a).round() as u8)
    };

    // the default is exactly the plain path
    let (plain, img) = styled(&base, &layers, BaseStyle::default(), region, canvas);
    assert_eq!(img.get_pixel(right.0, right.1), plain.get_pixel(right.0, right.1));
    assert_eq!(img.get_pixel(left.0, left.1).0, c7);

    // hidden: black where there is no label, the label alone where there is; the letterbox stays background
    let hidden = BaseStyle { visible: false, ..BaseStyle::default() };
    let (plain, img) = styled(&base, &layers, hidden, region, canvas);
    assert_eq!(img.get_pixel(right.0, right.1).0, [0, 0, 0]);
    assert_eq!(img.get_pixel(left.0, left.1).0, c7);
    assert_eq!(img.get_pixel(pad.0, pad.1), plain.get_pixel(pad.0, pad.1));
    // hidden with no layers at all: the slice is black
    let (_, img) = styled(&base, &[], hidden, region, canvas);
    assert_eq!(img.get_pixel(right.0, right.1).0, [0, 0, 0]);

    // 40% opaque, no layers: faded towards black
    let faded = BaseStyle { opacity: 0.4, ..BaseStyle::default() };
    let (plain, img) = styled(&base, &[], faded, region, canvas);
    let p = plain.get_pixel(right.0, right.1).0;
    assert_eq!(img.get_pixel(right.0, right.1).0, fade([0, 0, 0], p, 0.4));

    // drawn over the label layer: opaque, it covers it; at 40%, the label shows through
    let over = BaseStyle { below: 1, ..BaseStyle::default() };
    let (plain, img) = styled(&base, &layers, over, region, canvas);
    assert_eq!(img.get_pixel(left.0, left.1), plain.get_pixel(left.0, left.1));
    let (plain, img) = styled(&base, &layers, BaseStyle { below: 1, opacity: 0.4, visible: true }, region, canvas);
    let p = plain.get_pixel(left.0, left.1).0;
    assert_eq!(img.get_pixel(left.0, left.1).0, fade(c7, p, 0.4));
    assert_eq!(img.get_pixel(right.0, right.1).0, fade([0, 0, 0], plain.get_pixel(right.0, right.1).0, 0.4));
}

#[test]
fn stack_rows_and_moves() {
    let dir = tempfile::tempdir().unwrap();
    let a = synth::diag([4, 4, 4], [2.0; 3]);
    let mut l = Layers::default();
    for n in ["a.nii", "b.nii"] {
        l.push(Layer::scalar(write(dir.path(), n, [4, 4, 4], DType::U8, a, |i, _, _| i as f64)));
    }
    // rows bottom first: base, a, b
    assert_eq!((0..3).map(|r| l.sel_at(r)).collect::<Vec<_>>(), [0, 1, 2]);
    // the base moves up past a, then past b; it stays selection 0
    assert_eq!(l.shift(0, false), 0);
    assert_eq!((l.base().below, l.row_of(0)), (1, 1));
    assert_eq!((0..3).map(|r| l.sel_at(r)).collect::<Vec<_>>(), [1, 0, 2]);
    assert_eq!(l.shift(0, false), 0);
    assert_eq!(l.base().below, 2);
    assert_eq!(l.shift(0, false), 0, "already at the top");
    assert_eq!(l.base().below, 2);
    // a layer moving down past the base: one fewer layer under it
    assert_eq!(l.shift(2, false), 2);
    assert_eq!((0..3).map(|r| l.sel_at(r)).collect::<Vec<_>>(), [1, 0, 2]);
    // two layers swap: the moved one's selection follows it
    assert_eq!(l.shift(2, true), 2);
    assert_eq!(l.base().below, 2);
    assert_eq!(l.shift(1, false), 2);
    // removing a layer under the base keeps the base's place in the stack
    l.remove(0);
    assert_eq!((l.base().below, l.row_of(0)), (1, 1));
    let g = l.generation();
    l.base_mut().visible = false;
    assert!(l.generation() > g, "base changes redraw");
}

#[test]
fn base_row_keys_in_the_layers_panel() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let seg = synth::write(&dir.path().join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, _, _, _| {
        (i % 3) as f64
    })
    .unwrap();
    load_layer(&mut a, LayerSpec::new(seg, Kind::Labels), false);
    press(&mut a, "L");
    assert_eq!(a.stack.sel, 0);
    // Space hides the base, + - fade it (10% steps)
    press(&mut a, "Space");
    assert!(!a.stack.layers.base().visible);
    assert!(draw(&a, 200, 40).lines().next().unwrap().contains("base hidden"));
    press(&mut a, "Space - - -");
    assert!(a.stack.layers.base().visible);
    assert!((a.stack.layers.base().opacity - 0.7).abs() < 1e-6);
    // ⇧↓ moves the base above the label layer; the rows follow, and ↑ from the base reaches the layer
    key(&mut a, KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!((a.stack.sel, a.stack.layers.base().below), (0, 1));
    press(&mut a, "Up");
    assert_eq!(a.stack.sel, 1);
    let text = draw(&a, 200, 40);
    let row = |name: &str| text.lines().skip(1).position(|l| l.contains(name) && l.contains('●')).unwrap();
    // rows show names without the extension
    let (base_line, seg_line) = (row("base"), row("seg"));
    assert!(seg_line < base_line, "the label layer is listed first (under the base):\n{text}");
    // d removes the layer; the base can't be removed
    press(&mut a, "d");
    assert_eq!((a.stack.layers.len(), a.stack.sel, a.stack.layers.base().below), (0, 0, 0));
    press(&mut a, "d");
    assert!(a.vol.is_some());
    // v outside the panel works on the base too
    press(&mut a, "Esc v");
    assert!(!a.stack.layers.base().visible);
}

/// Feed the browser the listing it asked for, as the main loop does.
fn list(a: &mut App) {
    let (dir, id) = a.req.listing.take().expect("a listing was asked for");
    let r = voxbox_core::files::list_dir(&dir);
    a.on_msg(Msg::Listed(id, dir, r));
}

/// Select the browser row named `name` (a directory ends in `/`).
fn select(a: &mut App, name: &str) {
    let text = draw(a, 120, 40);
    let rows = a.browse_rows();
    let p = a.files.picker.as_ref().unwrap();
    let entries = p.browse.entries.as_ref().unwrap();
    let i = rows
        .iter()
        .position(|r| matches!(r, voxbox_core::app::Row::Entry(i) if entries[*i].name == name))
        .unwrap_or_else(|| panic!("{name} not listed:\n{text}"));
    a.files.picker.as_mut().unwrap().sel = i;
}

#[test]
fn adding_a_layer_by_browsing_starts_beside_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let base = dir.path().join("base.nii");
    a.set_files(vec![base.clone()]);
    a.files.want = None;
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let spec = Spec::new([24, 28, 26, 1], DType::U8, aff);
    synth::write(&dir.path().join("mask.nii"), &spec, |i, _, _, _| (i > 10) as u8 as f64).unwrap();
    std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
    press(&mut a, "L a");
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!((p.purpose, p.tab), (Purpose::AddLayer, Tab::Browse));
    assert_eq!(p.browse.dir, voxbox_core::app::absolute(dir.path()));
    list(&mut a);
    let text = draw(&a, 120, 40);
    assert!(text.contains("mask.nii") && !text.contains("notes.txt"), "images only:\n{text}");
    select(&mut a, "mask.nii");
    press(&mut a, "Enter");
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.list, [base], "adding a layer leaves the files alone");
    let loads = a.begin_layer_loads();
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].0.file_name().unwrap(), "mask.nii");
    assert_eq!(a.files.browse_dir.as_deref(), Some(voxbox_core::app::absolute(dir.path()).as_path()));
}

#[test]
fn t_picks_a_colour_table_for_a_labels_layer() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let seg = write(dir.path(), "seg.nii", [24, 28, 26], DType::I16, aff, block_label);
    a.stack.layers.push(Layer::labels(seg, Lut::default()));
    let stat = write(dir.path(), "stat.nii", [24, 28, 26], DType::F32, aff, |i, _, _| i as f64 * 0.37);
    a.stack.layers.push(Layer::scalar(stat));
    std::fs::create_dir(dir.path().join("tables")).unwrap();
    std::fs::write(dir.path().join("tables/good.txt"), "0 Unknown 0 0 0 0\n1 Left-Thing 255 0 0 0\n").unwrap();
    std::fs::write(dir.path().join("tables/bad.lut"), "not a table\n").unwrap();
    std::fs::write(dir.path().join("tables/img.nii"), "").unwrap();

    // the scalar layer has no table
    press(&mut a, "L");
    a.stack.sel = 2;
    press(&mut a, "T");
    assert!(a.files.picker.is_none());
    // the labels layer: the browser opens beside its image, listing tables
    a.stack.sel = 1;
    press(&mut a, "T");
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!((p.purpose, p.tab), (Purpose::Lut(0), Tab::Browse));
    assert!(!a.has_files_tab(), "a table is only browsed for");
    list(&mut a);
    select(&mut a, "tables");
    key(&mut a, KeyCode::Right, KeyModifiers::NONE);
    list(&mut a);
    let text = draw(&a, 120, 40);
    assert!(text.contains("good.txt") && text.contains("bad.lut") && !text.contains("img.nii"), "{text}");
    // a file that isn't a table: the error is shown and the picker stays
    select(&mut a, "bad.lut");
    press(&mut a, "Enter");
    let p = a.files.picker.as_ref().expect("still open");
    assert!(p.note.as_ref().is_some_and(|(e, err)| *err && e.contains("bad.lut")), "{:?}", p.note);
    select(&mut a, "good.txt");
    press(&mut a, "Enter");
    assert!(a.files.picker.is_none());
    let Style::Labels { lut, .. } = &a.stack.layers.list()[0].style else { panic!("labels") };
    assert_eq!(lut.source.as_deref(), Some(dir.path().join("tables/good.txt").as_path()));
    assert_eq!(lut.name(1), Some("Left-Thing"));
}

// ---------------------------------------------------------------------------------------------------------------
// Volumes of 4D layers, and a layer made the base

/// A 4D image of `nt` volumes on a 20³ 2 mm grid shifted by `dx` voxels along x; the value is
/// `offset + 100·t + 1 + i`, so every voxel and volume is told apart (and never 0, which overlays leave transparent).
fn series(dir: &Path, name: &str, nt: usize, dx: f64, offset: f64) -> std::path::PathBuf {
    let mut aff = synth::diag([20, 20, 20], [2.0; 3]);
    aff[0][3] += 2.0 * dx;
    let s = Spec::new([20, 20, 20, nt], DType::F32, aff);
    synth::write(&dir.join(name), &s, |i, _, _, t| offset + 100.0 * t as f64 + 1.0 + i as f64).unwrap()
}

fn app_on(path: &Path) -> App {
    let mut a = App::new(path.display().to_string(), ColorMode::TrueColor, 2.0);
    a.set_files(vec![path.to_path_buf()]);
    a.files.want = None;
    a.set_volume(open(path));
    a
}

fn arrow(a: &mut App, right: bool) {
    key(a, if right { KeyCode::Right } else { KeyCode::Left }, KeyModifiers::NONE);
}

#[test]
fn arrows_step_the_selected_layers_volume_and_pin_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 5, 0.0, 10_000.0), Kind::Scalar), true);
    assert_eq!(a.stack.sel, 1);
    let value = |a: &App| sample_at(a.vol.as_ref().unwrap(), a.stack.layers.get(0).unwrap(), a.nav.cursor, a.nav.t);
    let v0 = value(&a);
    // the overlay steps on its own, pinned there; the base stays
    arrow(&mut a, true);
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (0, LayerT::Fixed(1)));
    assert_eq!(value(&a), v0 + 100.0, "the value shown comes from the overlay's volume 1");
    assert!(draw(&a, 200, 40).lines().next().unwrap().contains("vol 1 of 0–4"), "the header gives the layer's volume");
    // ] clamps to the layer's last volume
    press(&mut a, "]");
    assert_eq!(a.stack.layers.get(0).unwrap().t, LayerT::Fixed(4));
    arrow(&mut a, false);
    assert_eq!(a.stack.layers.get(0).unwrap().t, LayerT::Fixed(3));
    // with the base selected, the base steps alone
    a.stack.sel = 0;
    arrow(&mut a, true);
    arrow(&mut a, true);
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (2, LayerT::Fixed(3)));
    assert_eq!(value(&a), v0 + 300.0);
    // the wheel over the time-series plot steps what the plot shows: the selected 4D layer
    a.stack.sel = 1;
    draw(&a, 200, 40);
    let ts = a.pointer.hits.borrow().ts.expect("the plot is drawn").graph;
    a.handle_mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: ts.x + 1,
        row: ts.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (2, LayerT::Fixed(4)));
}

#[test]
fn the_time_series_plot_follows_the_selected_4d_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    // one voxel along x from the base: base voxel i is the layer's voxel i − 1
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 8, 1.0, 10_000.0), Kind::Scalar), false);
    let plot = |a: &App| draw(a, 200, 40).lines().find(|l| l.contains("time series")).unwrap().to_string();
    let vox = a.vol.as_ref().unwrap().canon.voxel(a.nav.cursor);
    // the base selected: its own series, named (layers are open, so which image is plotted is said)
    let title = plot(&a);
    assert!(title.contains("time series · dwi1.nii"), "{title}");
    assert!(title.contains(&format!("vox {} {} {}", vox[0], vox[1], vox[2])), "{title}");
    assert_eq!(a.pointer.hits.borrow().ts.unwrap().nt, 5);
    // the layer selected: its series, at its own voxel under the cursor
    a.stack.sel = 1;
    let title = plot(&a);
    assert!(title.contains("time series · dwi2.nii"), "{title}");
    assert!(title.contains(&format!("vox {} {} {}", vox[0] - 1, vox[1], vox[2])), "{title}");
    let ts = a.pointer.hits.borrow().ts.unwrap();
    assert_eq!(ts.nt, 8);
    // a click on the plot pins the layer at that volume; the base stays
    let col = (ts.graph.x..ts.graph.right()).find(|&c| ts.volume_at(c) == 6).unwrap();
    click(&mut a, col, ts.graph.y + 1);
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (0, LayerT::Fixed(6)));
    // the cursor off the layer's edge: said so, the plot still drawn
    a.nav.cursor = a.vol.as_ref().unwrap().canon.from_voxel([0, vox[1], vox[2]]);
    assert!(plot(&a).contains("cursor outside this image"));
    // the base again
    a.stack.sel = 0;
    assert!(plot(&a).contains("time series · dwi1.nii"));
    assert_eq!(a.pointer.hits.borrow().ts.unwrap().nt, 5);
}

#[test]
fn a_3d_base_has_a_plot_while_its_4d_layer_is_selected() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "t1.nii", 1, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi.nii", 6, 0.0, 0.0), Kind::Scalar), true);
    assert_eq!(a.stack.sel, 1);
    draw(&a, 200, 40);
    assert_eq!(a.pointer.hits.borrow().ts.map(|h| h.nt), Some(6));
    a.stack.sel = 0;
    draw(&a, 200, 40);
    assert!(a.pointer.hits.borrow().ts.is_none(), "a 3D base has no series");
}

#[test]
fn playback_steps_the_selected_4d_layer_and_loops_within_its_own_volumes() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 3, 0.0, 10_000.0), Kind::Scalar), true);
    assert_eq!(a.stack.sel, 1);
    press(&mut a, "Space");
    assert!(a.playback.run.is_some());
    let mut seen = Vec::new();
    for _ in 0..4 {
        let due = a.playback.run.unwrap().next;
        a.tick(due);
        seen.push(a.stack.layers.get(0).unwrap().t);
    }
    assert_eq!(seen, [LayerT::Fixed(1), LayerT::Fixed(2), LayerT::Fixed(0), LayerT::Fixed(1)]);
    assert_eq!(a.nav.t, 0, "the base stays where it was");
    // and backward, wrapping round within the layer's own three volumes
    a.playback.fps = -a.playback.fps;
    let mut back = Vec::new();
    for _ in 0..3 {
        let due = a.playback.run.unwrap().next;
        a.tick(due);
        back.push(a.stack.layers.get(0).unwrap().t);
    }
    assert_eq!(back, [LayerT::Fixed(0), LayerT::Fixed(2), LayerT::Fixed(1)]);
    assert_eq!(a.nav.t, 0);
}

#[test]
fn a_volume_typed_in_the_go_to_prompt_goes_to_the_selected_4d_layer() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 8, 0.0, 10_000.0), Kind::Scalar), true);
    assert_eq!(a.stack.sel, 1);
    let vox = |a: &App| a.vol.as_ref().unwrap().canon.voxel(a.nav.cursor);
    // the layer is selected: it is pinned at the typed volume (within its own 8), the base stays
    press(&mut a, ": 1 , 2 , 3 , 6 Enter");
    assert_eq!(vox(&a), [1, 2, 3]);
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (0, LayerT::Fixed(6)));
    // the base is selected: its volume moves (clamped to its own 5), the layer stays pinned
    a.stack.sel = 0;
    press(&mut a, ": 4 , 5 , 6 , 9 Enter");
    assert_eq!(vox(&a), [4, 5, 6]);
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (4, LayerT::Fixed(6)));
}

#[test]
fn layers_with_other_volume_counts_step_within_their_own() {
    let dir = tempfile::tempdir().unwrap();
    // a 4D layer over a 3D base: following, it is stuck on its first volume
    let mut a = app_on(&series(dir.path(), "t1.nii", 1, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "bold.nii", 3, 0.0, 0.0), Kind::Scalar), true);
    assert_eq!(a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 1), 0);
    arrow(&mut a, true);
    press(&mut a, "]");
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().t), (0, LayerT::Fixed(2)));
    assert_eq!(a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 1), 2);
    // a 4D layer of 3 volumes over a base of 5
    let mut a = app_on(&series(dir.path(), "dwi.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "bold.nii", 3, 0.0, 0.0), Kind::Scalar), true);
    press(&mut a, "]");
    assert_eq!((a.nav.t, a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 5)), (0, 2));
}

#[test]
fn f_pins_or_follows_and_is_left_alone_for_3d_layers() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 5, 0.0, 0.0), Kind::Scalar), true);
    a.nav.t = 2;
    press(&mut a, "L");
    assert_eq!(a.panels.meta, Some(Meta::Layers));
    press(&mut a, "f");
    assert_eq!(a.stack.layers.get(0).unwrap().t, LayerT::Fixed(2), "pinned where it was");
    a.stack.sel = 0;
    arrow(&mut a, true);
    a.stack.sel = 1;
    assert_eq!(a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 5), 2);
    press(&mut a, "f");
    assert_eq!(a.stack.layers.get(0).unwrap().t, LayerT::Follow);
    assert_eq!(a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 5), 3, "follows the base again");
    // a 3D layer: arrows step the base, and f stays the zoom view's "centre on the cursor"
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "mask.nii", 1, 0.0, 0.0), Kind::Scalar), true);
    assert_eq!(a.stack.sel, 2);
    arrow(&mut a, true);
    assert_eq!(a.nav.t, 4);
    press(&mut a, "z");
    assert!(a.layout.zoom.is_some());
    press(&mut a, "f");
    assert!(a.layout.zooms[a.layout.zoom.unwrap() as usize].center.is_some(), "f centred the zoom view");
}

#[test]
fn m_makes_a_layer_the_base() {
    let dir = tempfile::tempdir().unwrap();
    let base_path = series(dir.path(), "dwi1.nii", 5, 0.0, 0.0);
    // shifted by a whole voxel: the cursor's world position exists on both grids
    let other = series(dir.path(), "dwi2.nii", 4, 1.0, 10_000.0);
    let mut a = app_on(&base_path);
    load_layer(&mut a, LayerSpec::new(other.clone(), Kind::Scalar), false);
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi3.nii", 5, 0.0, 0.0), Kind::Scalar), false);
    let seg = synth::write(
        &dir.path().join("seg.nii"),
        &Spec::new([20, 20, 20, 1], DType::U8, synth::diag([20, 20, 20], [2.0; 3])),
        |i, _, _, _| (i % 3) as f64,
    )
    .unwrap();
    load_layer(&mut a, LayerSpec::new(seg, Kind::Labels), false);
    a.nav.t = 2;
    a.nav.cursor = [8, 9, 10];
    let mm = a.vol.as_ref().unwrap().canon.world(a.nav.cursor);
    let shown: Vec<usize> = a.stack.layers.list().iter().map(|l| l.volume_index(2, 5)).collect();
    assert_eq!(shown, [0, 2, 0], "dwi2 has another volume count, so it shows its first");
    press(&mut a, "L");
    // a label layer can't be the base
    a.stack.sel = 3;
    press(&mut a, "m");
    assert_eq!(a.vol.as_ref().unwrap().path, base_path);
    // dwi2 and the base trade places
    a.stack.sel = 1;
    let g = a.stack.layers.generation();
    press(&mut a, "m");
    let v = a.vol.as_ref().unwrap();
    assert_eq!(v.path, other);
    assert_eq!(a.stack.layers.get(0).unwrap().vol.path, base_path);
    assert_eq!(a.stack.sel, 0, "the new base is selected");
    assert!(a.stack.layers.generation() > g);
    assert_eq!(v.canon.world(a.nav.cursor), mm, "the cursor keeps its world position");
    assert_eq!((a.display.window.lo, a.display.window.hi), v.range);
    assert_eq!(a.files.list[a.files.idx], other);
    // every image keeps showing the volume it showed
    assert_eq!(a.nav.t, 0);
    assert_eq!(a.stack.layers.get(0).unwrap().t, LayerT::Fixed(2));
    assert_eq!(a.stack.layers.get(1).unwrap().t, LayerT::Fixed(2), "dwi3 no longer matches the base, so it is pinned");
    let now: Vec<usize> = a.stack.layers.list().iter().map(|l| l.volume_index(a.nav.t, v.nt)).collect();
    assert_eq!(now, [2, 2, 0]);
    // the old base, now a layer, keeps the layer slot's colour map
    assert!(matches!(a.stack.layers.get(0).unwrap().style, Style::Scalar { cmap: Colormap::Hot, .. }));
    // and it can come back
    a.stack.sel = 1;
    press(&mut a, "m");
    assert_eq!(a.vol.as_ref().unwrap().path, base_path);
    assert_eq!(a.nav.t, 2);
    assert_eq!(a.stack.layers.get(0).unwrap().volume_index(a.nav.t, 5), 0);
}

fn click(a: &mut App, col: u16, row: u16) {
    use voxbox_core::input::MouseButton;
    a.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn the_layers_panel_is_a_slim_column_as_tall_as_its_content() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 6, 0.0, 0.0), Kind::Scalar), true);
    press(&mut a, "L");
    let text = draw(&a, 240, 60);
    let (panel, ts) = {
        let h = a.pointer.hits.borrow();
        (h.panel.unwrap(), h.ts.unwrap().panel)
    };
    assert_eq!(panel.width, 60, "slim, whatever the terminal width");
    assert!(panel.height < 30, "only as tall as its content: {panel:?}\n{text}");
    assert!(text.contains("window, colours"), "room for the key grid\n{text}");
    // the time series runs under the images and the panel
    assert_eq!((ts.x, ts.width), (0, 240));
    // the box keeps its size and place while ↑↓, stepping volumes and pinning
    for k in ["Up", "Down", "Right", "f", "]", "f"] {
        if k == "Right" {
            key(&mut a, KeyCode::Right, KeyModifiers::NONE);
        } else {
            press(&mut a, k);
        }
        draw(&a, 240, 60);
        assert_eq!(a.pointer.hits.borrow().panel, Some(panel), "after {k}");
    }
    // the header tab keeps its wide, full-height column beside the images and the plot
    press(&mut a, "i");
    draw(&a, 240, 60);
    let h = a.pointer.hits.borrow();
    assert_eq!(h.panel.unwrap().width, 90);
    assert!(h.ts.unwrap().panel.width < 240);
}

#[test]
fn either_line_of_a_layer_row_selects_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    load_layer(&mut a, LayerSpec::new(phantom(dir.path(), "two.nii", -6.0).path.clone(), Kind::Scalar), false);
    press(&mut a, "L");
    assert_eq!(a.stack.sel, 0);
    draw(&a, 160, 40);
    let (x, ys) = {
        let h = a.pointer.hits.borrow();
        let ys: Vec<u16> = h.layer_rows.iter().filter(|(s, _)| *s == 1).map(|r| r.1).collect();
        (h.panel.unwrap().x + 3, ys)
    };
    assert_eq!(ys.len(), 2, "two lines a row");
    assert_eq!(ys[1], ys[0] + 1);
    click(&mut a, x, ys[1]);
    assert_eq!(a.stack.sel, 1);
}

#[test]
fn the_key_grid_gives_way_on_a_short_terminal_and_messages_wrap() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    press(&mut a, "L");
    // no layers: the message is wrapped in the slim panel, not cut
    let text = draw(&a, 120, 50);
    for w in ["No layers.", "segmentation),", "--labels."] {
        assert!(text.contains(w), "{w}\n{text}");
    }
    assert!(text.contains("window, colours"), "{text}");
    // the window box under the panel goes before the key grid does
    let text = draw(&a, 120, 40);
    assert!(text.contains("No layers.") && text.contains("window · base.nii"), "{text}");
    assert!(!text.contains("window, colours"), "{text}");
    let text = draw(&a, 120, 16);
    assert!(text.contains("No layers.") && !text.contains("window, colours"), "{text}");
}

#[test]
fn the_layers_panel_takes_the_spare_grid_cell() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_on(&series(dir.path(), "dwi1.nii", 5, 0.0, 0.0));
    load_layer(&mut a, LayerSpec::new(series(dir.path(), "dwi2.nii", 6, 0.0, 0.0), Kind::Scalar), true);
    press(&mut a, "L");
    let text = draw(&a, 120, 60);
    let (panel, cell, ts) = {
        let h = a.pointer.hits.borrow();
        let at = |p: Plane| h.panes.iter().find(|x| x.0 == p).unwrap().1;
        let (c, s) = (at(Plane::Coronal), at(Plane::Sagittal));
        (h.panel.unwrap(), ratatui::layout::Rect { x: c.x, y: s.y, width: c.width, height: s.height }, h.ts.unwrap())
    };
    // in place of the info box, with the window box at its bottom
    let win = a.pointer.hits.borrow().win.as_ref().unwrap().area;
    assert_eq!((panel.x, panel.y, panel.width), (cell.x, cell.y, cell.width), "{text}");
    assert_eq!((win.x, win.width, win.y, win.bottom()), (cell.x, cell.width, panel.bottom(), cell.bottom()), "{text}");
    assert!(!text.contains("info"), "{text}");
    assert_eq!(ts.panel.width, 120, "the time series runs the whole width");
    press(&mut a, "Down");
    draw(&a, 120, 60);
    assert_eq!(a.pointer.hits.borrow().panel, Some(panel));
    // no spare cell in the zoom view: a slim column again
    a.layout.zoom = Some(Plane::Axial);
    draw(&a, 120, 60);
    let p = a.pointer.hits.borrow().panel.unwrap();
    assert!(p.width <= 60 && p.x + p.width == 120, "{p:?}");
}

#[test]
fn panel_names_keep_both_ends_and_folders_are_absolute() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path()); // the base is at the relative path data/base.nii
    let long = "sub-LS64884_ses-20240724_acq-6shell_dir-PA_run-1_dwi.nii";
    load_layer(&mut a, LayerSpec::new(phantom(dir.path(), long, -6.0).path.clone(), Kind::Scalar), false);
    press(&mut a, "L");
    let text = draw(&a, 120, 40);
    let row = text.lines().find(|l| l.contains("● 2")).unwrap();
    assert!(row.contains("sub-LS64884") && row.contains("run-1_dwi"), "subject and suffix:\n{row}");
    // the base's folder, made absolute (not `data` or `.`)
    let cwd = std::env::current_dir().unwrap();
    let last = cwd.file_name().unwrap().to_string_lossy().to_string();
    assert!(text.contains(&format!("{last}/data")), "{text}");
}

#[test]
fn the_gradients_strip_follows_the_selected_4d_image() {
    let dir = tempfile::tempdir().unwrap();
    let base = series(dir.path(), "dwi1.nii", 5, 0.0, 0.0);
    std::fs::write(dir.path().join("dwi1.bval"), "0 1000 1000 2000 2000").unwrap();
    let other = series(dir.path(), "dwi2.nii", 4, 1.0, 10_000.0);
    std::fs::write(dir.path().join("dwi2.bval"), "0 700 700 700").unwrap();
    let mut a = app_on(&base);
    load_layer(&mut a, LayerSpec::new(other, Kind::Scalar), false);
    press(&mut a, "L");
    let text = draw(&a, 240, 60);
    assert!(text.contains("gradients · 3 shells · b0×1 · 1000×2 · 2000×2"), "{text}");
    let (ts, g) = {
        let h = a.pointer.hits.borrow();
        (h.ts.unwrap(), h.grad.unwrap())
    };
    // under the plot, across the images and the panel
    assert_eq!((g.panel.x, g.panel.width, g.panel.y), (0, 240, ts.panel.bottom()));
    assert_eq!(g.nt, 5);
    // the layer selected: its own table, at its own volume
    a.stack.sel = 1;
    press(&mut a, "]");
    let text = draw(&a, 240, 60);
    assert!(text.contains("gradients · 2 shells · b0×1 · 700×3"), "{text}");
    assert!(text.contains("vol 3 · b=700"), "{text}");
    assert_eq!(a.pointer.hits.borrow().grad.unwrap().nt, 4);
    // the base selected again: back to its table
    a.stack.sel = 0;
    let text = draw(&a, 240, 60);
    assert!(text.contains("gradients · 3 shells · b0×1 · 1000×2 · 2000×2"), "{text}");
    // the layer's table comes along when it becomes the base
    a.stack.sel = 1;
    press(&mut a, "m");
    let text = draw(&a, 240, 60);
    assert!(text.contains("gradients · 2 shells · b0×1 · 700×3"), "{text}");
    assert_eq!(a.pointer.hits.borrow().grad.unwrap().nt, 4);
}

#[test]
fn the_layers_panel_keys_and_dots_are_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    load_layer(&mut a, LayerSpec::new(phantom(dir.path(), "two.nii", -6.0).path.clone(), Kind::Scalar), true);
    press(&mut a, "L");
    // focus on the panes: a click on the grid must still reach the panel
    a.panels.meta_focus = false;
    draw(&a, 160, 40);
    let (panel, space) = {
        let h = a.pointer.hits.borrow();
        let space = h.keys.iter().find(|k| k.1.code == KeyCode::Char(' ')).map(|k| k.0).expect("a Space button");
        (h.panel.unwrap(), space)
    };
    assert!(panel.contains((space.x, space.y).into()), "in the panel's key grid");
    // Space in the grid: the panel takes the focus and the selected layer hides
    assert!(a.stack.layers.get(0).unwrap().visible);
    click(&mut a, space.x, space.y);
    assert!(a.panels.meta_focus);
    assert!(!a.stack.layers.get(0).unwrap().visible);
    // the base row's dot: selects it and hides the base
    draw(&a, 160, 40);
    let dot = a.pointer.hits.borrow().layer_dots.iter().find(|d| d.0 == 0).unwrap().1;
    click(&mut a, dot.x + 1, dot.y);
    assert_eq!(a.stack.sel, 0);
    assert!(!a.stack.layers.base().visible);
}

// The layer strip: each image of the stack on its own, beside the panes where there is room.

/// Add a label layer on the base's grid, for the strip tests.
fn add_seg(a: &mut App, dir: &Path) {
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let seg = synth::write(&dir.join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, j, _, _| {
        ((i / 3 + j / 3) % 4) as f64
    })
    .unwrap();
    load_layer(a, LayerSpec::new(seg, Kind::Labels), false);
}

/// The strip's thumbnails as last drawn: (layer selection, plane, cells).
fn thumbs(a: &App) -> Vec<(usize, Plane, ratatui::layout::Rect)> {
    a.pointer.hits.borrow().strip.iter().map(|(s, p, r, _)| (*s, *p, *r)).collect()
}

#[test]
fn the_layer_strip_shows_each_image_where_there_is_room() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    // off until asked for, layers or not
    assert!(!a.panels.show_strip);
    add_seg(&mut a, dir.path());
    draw(&a, 200, 50);
    assert!(thumbs(&a).is_empty(), "off by default");
    press(&mut a, "u");
    // no layers: no strip, whatever the room
    let mut bare = app_with(dir.path());
    bare.panels.show_strip = true;
    draw(&bare, 200, 50);
    assert!(thumbs(&bare).is_empty());
    let text = draw(&a, 200, 50);
    let t = thumbs(&a);
    // the base and the layer, each in every plane, in the panes' order
    let want: Vec<(usize, Plane)> =
        [0, 1].into_iter().flat_map(|s| Plane::ALL.into_iter().map(move |p| (s, p))).collect();
    assert_eq!(t.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), want, "{text}");
    assert!(text.contains("layer thumbnails") && text.contains("● 2 seg"), "{text}");
    // clear of the panes, and every thumbnail big enough to read
    let panes: Vec<_> = a.pointer.hits.borrow().panes.iter().map(|p| p.1).collect();
    assert_eq!(panes.len(), 3);
    for (_, _, r) in &t {
        assert!(panes.iter().all(|p| !p.intersects(*r)), "{r:?} over a pane\n{text}");
        assert!(r.width >= voxbox_core::ui::strip::MIN_THUMB_W && r.height >= voxbox_core::ui::strip::MIN_THUMB_H);
    }
    // a hidden layer keeps its thumbnail, marked hidden
    press(&mut a, "V");
    let text = draw(&a, 200, 50);
    assert_eq!(thumbs(&a).len(), 6);
    assert!(text.contains("○ 2 seg · hidden"), "{text}");
    press(&mut a, "V");
    // `u` takes it away, and the panes get the room back
    let before = panes[0];
    press(&mut a, "u");
    draw(&a, 200, 50);
    assert!(thumbs(&a).is_empty());
    let after = a.pointer.hits.borrow().panes[0].1;
    assert!(after.height > before.height, "{before:?} → {after:?}");
    press(&mut a, "u");
    draw(&a, 200, 50);
    assert_eq!(thumbs(&a).len(), 6);
    // not in the zoom view or the lightbox, and not where the panes would be left too small
    for k in ["z", "m"] {
        press(&mut a, k);
        draw(&a, 200, 50);
        assert!(thumbs(&a).is_empty(), "{k}");
        press(&mut a, "Esc");
    }
    draw(&a, 80, 24);
    assert!(thumbs(&a).is_empty());
    // a hidden pane has no thumbnails either
    press(&mut a, "x");
    draw(&a, 200, 50);
    assert_eq!(thumbs(&a).len(), 4);
}

#[test]
fn the_layer_strip_goes_where_it_leaves_the_panes_most() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    a.panels.show_strip = true;
    add_seg(&mut a, dir.path());
    let strip = |a: &App, cols: u16, rows: u16| {
        let text = draw(a, cols, rows);
        let t = thumbs(a);
        assert!(!t.is_empty(), "{cols}×{rows}\n{text}");
        let panes = a.pointer.hits.borrow().panes.iter().map(|p| p.1).reduce(|x, y| x.union(y)).unwrap();
        (t.iter().map(|x| x.2).reduce(|x, y| x.union(y)).unwrap(), panes)
    };
    // wide and short: down the right side
    let (s, p) = strip(&a, 240, 40);
    assert!(s.x >= p.right(), "{s:?} right of {p:?}");
    // tall enough: along the bottom
    let (s, p) = strip(&a, 160, 60);
    assert!(s.y >= p.bottom(), "{s:?} under {p:?}");
    // with the layers panel open, only along the bottom (never between the panes and the panel)
    press(&mut a, "L");
    let text = draw(&a, 240, 60);
    let t = thumbs(&a);
    let panel = a.pointer.hits.borrow().panel.unwrap();
    assert!(!t.is_empty(), "{text}");
    assert!(t.iter().all(|x| x.2.y >= panel.bottom()), "{text}");
}

fn mouse(a: &mut App, kind: MouseEventKind, col: u16, row: u16) {
    a.handle_mouse(MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE });
}

#[test]
fn a_thumbnail_click_selects_first_then_moves_the_cursor() {
    use voxbox_core::input::MouseButton::Left;
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    a.panels.show_strip = true;
    add_seg(&mut a, dir.path());
    press(&mut a, "2");
    draw(&a, 200, 50);
    assert_eq!((a.stack.sel, a.nav.active), (0, Plane::Coronal));
    let thumb = |a: &App, sel: usize, p: Plane| thumbs(a).into_iter().find(|t| t.0 == sel && t.1 == p).unwrap().2;
    let r = thumb(&a, 1, Plane::Axial);
    let start = a.nav.cursor;
    let n = Plane::Axial.normal();
    // the first click (off the crosshair) selects the layer and its pane; neither it nor a drag from it moves the
    // cursor
    click(&mut a, r.x + 1, r.y + 1);
    assert_eq!((a.stack.sel, a.nav.active), (1, Plane::Axial), "the layer and its pane are selected");
    mouse(&mut a, MouseEventKind::Drag(Left), r.x + 3, r.y + 2);
    assert_eq!(a.nav.cursor, start, "the selecting click leaves the cursor");
    mouse(&mut a, MouseEventKind::Up(Left), r.x + 3, r.y + 2);
    // now current: a click there moves the cursor, on the same slice
    draw(&a, 200, 50);
    click(&mut a, r.x + 1, r.y + 1);
    let first = a.nav.cursor;
    assert_ne!(first, start, "a further click moves the cursor");
    assert_eq!(first[n], start[n], "on the same slice");
    // and a drag carries it with the pointer, until the button is let go
    mouse(&mut a, MouseEventKind::Drag(Left), r.right() - 2, r.bottom() - 2);
    let dragged = a.nav.cursor;
    assert_ne!(dragged, first, "the drag moves the cursor");
    assert_eq!(dragged[n], start[n]);
    mouse(&mut a, MouseEventKind::Up(Left), r.right() - 2, r.bottom() - 2);
    mouse(&mut a, MouseEventKind::Drag(Left), r.x + 1, r.y + 1);
    assert_eq!(a.nav.cursor, dragged, "no drag after the release");
    // another image and plane: the first click only selects them again
    draw(&a, 200, 50);
    let r = thumb(&a, 0, Plane::Sagittal);
    click(&mut a, r.x + 1, r.y + 1);
    assert_eq!((a.stack.sel, a.nav.active, a.nav.cursor), (0, Plane::Sagittal, dragged));
    // with the layers panel focused, the first click focuses the pane, even on the current image and plane
    press(&mut a, "L");
    assert!(a.panels.meta_focus);
    draw(&a, 200, 50);
    let r = thumb(&a, 0, Plane::Sagittal);
    click(&mut a, r.x + 1, r.y + 1);
    assert!(!a.panels.meta_focus, "the pane has the focus");
    assert_eq!((a.stack.sel, a.nav.active, a.nav.cursor), (0, Plane::Sagittal, dragged), "the cursor stays");
    click(&mut a, r.x + 1, r.y + 1);
    assert_ne!(a.nav.cursor, dragged, "then clicks point");
}

#[test]
fn a_thumbnail_shows_its_layer_alone_at_full_strength() {
    let dir = tempfile::tempdir().unwrap();
    let aff = synth::diag([20, 20, 20], [2.0; 3]);
    let base = write(dir.path(), "t1.nii", [20, 20, 20], DType::I16, aff, |i, j, k| (50 + i * 5 + j + k) as f64);
    let lab =
        |name: &str| write(dir.path(), name, [20, 20, 20], DType::U8, aff, |i, _, _| if i < 10 { 7.0 } else { 0.0 });
    // in the panes: hidden and faded
    let mut faint = Layer::labels(lab("a.nii"), Lut::default());
    faint.style.set_opacity(0.3);
    faint.visible = false;
    // the same layer opaque, over a hidden base
    let mut full = Layer::labels(lab("b.nii"), Lut::default());
    full.style.set_opacity(1.0);
    let hidden = BaseStyle { visible: false, ..BaseStyle::default() };
    let region = Region { x0: 0.0, x1: 20.0, y0: 0.0, y1: 20.0 };
    let (_, want) = styled(&base, std::slice::from_ref(&full), hidden, region, (60, 60));

    use voxbox_core::render::gfx::{Solo, overlay};
    let cursor = [10, 10, 10];
    let layers = [faint];
    let s = slice::extract(&base, Plane::Axial, cursor, 0, false);
    let win = Window { lo: base.range.0, hi: base.range.1 };
    let look = Look { window: win, cmap: Colormap::Gray, smooth: false };
    let o = |solo| overlay(&base, &layers, BaseStyle::default(), solo, Plane::Axial, cursor, 0, false, false);
    let got = paint_with(&s, (60, 60), region, look, Marks::default(), o(Some(Solo::Layer(0))).as_ref(), 10);
    assert!(got == want, "the layer alone over black, opaque though hidden and faded");
    // and the layer isn't the base: half of it is label 7, half black
    assert_eq!(got.get_pixel(10, 30).0, Lut::default().color(7));
    assert_eq!(got.get_pixel(50, 30).0, [0, 0, 0]);
    // the base's thumbnail is the base as it is without layers; a layer that isn't there draws no overlay
    assert!(o(Some(Solo::Base)).is_none());
    assert!(o(Some(Solo::Layer(1))).is_none());
    assert!(o(None).is_some_and(|o| !o.solo));
}

#[test]
fn the_layer_strip_sends_an_image_per_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
    add_seg(&mut a, dir.path());
    let images = |a: &App| -> usize {
        let mut term = Terminal::new(TestBackend::new(200, 50)).unwrap();
        term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer();
        (0..50).flat_map(|y| (0..200).map(move |x| (x, y))).filter(|&p| buf[p].symbol().contains("]1337;File=")).count()
    };
    assert_eq!(images(&a), 3, "the panes only, until the strip is asked for");
    press(&mut a, "u");
    assert_eq!(images(&a), 3 + 6, "the panes, then two images in three planes");
    press(&mut a, "u");
    assert_eq!(images(&a), 3);
}

#[test]
fn snapshot_layer_strip() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    a.panels.show_strip = true;
    add_seg(&mut a, dir.path());
    insta::assert_snapshot!(draw(&a, 160, 48));
}

#[test]
fn the_layer_strip_labels_select_and_its_border_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    a.panels.show_strip = true;
    add_seg(&mut a, dir.path());
    press(&mut a, "2");
    let text = draw(&a, 200, 50);
    assert_eq!(a.stack.sel, 0);
    // a click on the layer's label selects it, and nothing else changes
    let label = a.pointer.hits.borrow().strip_labels.iter().find(|l| l.0 == 1).unwrap().1;
    assert!(text.lines().nth(label.y as usize).unwrap().contains("● 2 seg"), "{text}");
    let (cursor, active) = (a.nav.cursor, a.nav.active);
    click(&mut a, label.x + 2, label.y);
    assert_eq!(a.stack.sel, 1, "the label selects its image");
    assert_eq!((a.nav.cursor, a.nav.active), (cursor, active), "the cursor and the focused pane stay");
    // and back to the base, by its label
    draw(&a, 200, 50);
    let base = a.pointer.hits.borrow().strip_labels.iter().find(|l| l.0 == 0).unwrap().1;
    click(&mut a, base.x + 2, base.y);
    assert_eq!(a.stack.sel, 0);
    // `u hide` on the strip's bottom border, a button
    let text = draw(&a, 200, 50);
    let (y, line) = text.lines().enumerate().find(|(_, l)| l.contains("u hide")).expect(&text);
    let bottom = thumbs(&a).iter().map(|t| t.2.bottom()).max().unwrap();
    assert!(y as u16 >= bottom && line.starts_with('╰'), "on the strip's bottom edge\n{text}");
    let x = line.chars().position(|c| c == 'u').unwrap() as u16;
    click(&mut a, x, y as u16);
    assert!(!a.panels.show_strip, "the button hides the strip");
    draw(&a, 200, 50);
    assert!(thumbs(&a).is_empty() && a.pointer.hits.borrow().strip_labels.is_empty());
}

/// The base and two layers (`two`, then `three`), the layers panel open and drawn.
fn stack_of_three(dir: &Path) -> App {
    let mut a = app_with(dir);
    for n in ["two.nii", "three.nii"] {
        load_layer(&mut a, LayerSpec::new(phantom(dir, n, -6.0).path.clone(), Kind::Scalar), false);
    }
    press(&mut a, "L");
    draw(&a, 160, 40);
    a
}

/// The stack, bottom first, by file name (`base` for the base).
fn stack_names(a: &App) -> Vec<String> {
    (0..a.stack.layers.rows())
        .map(|r| match a.stack.layers.sel_at(r) {
            0 => "base".to_string(),
            s => a.stack.layers.get(s - 1).unwrap().vol.path.file_stem().unwrap().to_string_lossy().to_string(),
        })
        .collect()
}

/// The screen row of stack row `r`'s second line, and a column inside the panel's rows (past the dot).
fn stack_row(a: &App, r: usize) -> (u16, u16) {
    let h = a.pointer.hits.borrow();
    let ys: Vec<u16> = h.layer_stack.iter().filter(|s| s.0 == r).map(|s| s.1).collect();
    (h.panel.unwrap().x + 4, ys[1])
}

#[test]
fn dragging_a_row_moves_it_through_the_stack_as_shift_arrows_do() {
    use voxbox_core::input::MouseButton::Left;
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_of_three(dir.path());
    assert_eq!(stack_names(&a), ["base", "two", "three"]);
    // the keyboard's answer, for comparison
    let mut k = stack_of_three(dir.path());
    k.stack.sel = 2;
    key(&mut k, KeyCode::Up, KeyModifiers::SHIFT);
    key(&mut k, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(stack_names(&k), ["three", "base", "two"]);

    // press on `three`, drag to the top row (one row at a time, with no frame drawn between), let go
    let (x, y2) = stack_row(&a, 2);
    let (_, y1) = stack_row(&a, 1);
    let (_, y0) = stack_row(&a, 0);
    click(&mut a, x, y2);
    assert_eq!(a.stack.sel, 2);
    mouse(&mut a, MouseEventKind::Drag(Left), x, y1);
    assert_eq!(stack_names(&a), ["base", "three", "two"]);
    mouse(&mut a, MouseEventKind::Drag(Left), x, y0);
    mouse(&mut a, MouseEventKind::Up(Left), x, y0);
    assert_eq!(stack_names(&a), stack_names(&k));
    assert_eq!(a.stack.layers.base().below, k.stack.layers.base().below);
    assert_eq!(a.stack.layers.base().below, 1, "one layer is now under the base");
    assert_eq!(stack_names(&a)[a.stack.layers.row_of(a.stack.sel)], "three", "the moved image stays selected");
    // released: a further drag moves nothing
    draw(&a, 160, 40);
    mouse(&mut a, MouseEventKind::Drag(Left), x, y2);
    assert_eq!(stack_names(&a), ["three", "base", "two"]);
}

#[test]
fn a_dragged_row_past_the_stack_stops_at_its_end_and_a_click_only_selects() {
    use voxbox_core::input::MouseButton::Left;
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_of_three(dir.path());
    // a click without a drag selects, and changes nothing
    let (x, y1) = stack_row(&a, 1);
    click(&mut a, x, y1);
    mouse(&mut a, MouseEventKind::Up(Left), x, y1);
    assert_eq!((a.stack.sel, stack_names(&a)), (1, vec!["base".into(), "two".into(), "three".into()]));
    // the base, dragged down into the details, goes to the top of the stack (the last row)
    let (_, y0) = stack_row(&a, 0);
    click(&mut a, x, y0);
    assert_eq!(a.stack.sel, 0);
    let bottom = a.pointer.hits.borrow().panel.unwrap().bottom() - 2;
    mouse(&mut a, MouseEventKind::Drag(Left), x, bottom);
    mouse(&mut a, MouseEventKind::Up(Left), x, bottom);
    assert_eq!(stack_names(&a), ["two", "three", "base"]);
    assert_eq!((a.stack.sel, a.stack.layers.base().below), (0, 2));
    // and dragged up past the panel, back to the bottom
    draw(&a, 160, 40);
    let (_, y2) = stack_row(&a, 2);
    click(&mut a, x, y2);
    mouse(&mut a, MouseEventKind::Drag(Left), x, 0);
    assert_eq!(stack_names(&a), ["base", "two", "three"]);
}

// ---- the Layer menu: the panel's keys, from anywhere ----

/// A base with a scalar map (selection 1, `zstat`) and a label map over it (selection 2, `seg`).
fn stack_app(dir: &Path) -> App {
    let mut a = app_with(dir);
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let z = synth::write(&dir.join("zstat.nii"), &Spec::new([24, 28, 26, 1], DType::F32, aff), |i, _, _, _| i as f64)
        .unwrap();
    let seg =
        synth::write(&dir.join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, _, _, _| (i % 3) as f64)
            .unwrap();
    load_layer(&mut a, LayerSpec::new(z, Kind::Scalar), false);
    load_layer(&mut a, LayerSpec::new(seg, Kind::Labels), false);
    a
}

/// What the Layer actions change: the selection, the base, and each layer's look and place.
fn stack_state(a: &App) -> String {
    let b = a.stack.layers.base();
    let layers: Vec<String> = a
        .stack
        .layers
        .list()
        .iter()
        .map(|l| {
            let outline = matches!(l.style, Style::Labels { outline: true, .. });
            format!("{} {:.1} {} {outline} {:?}", l.name(), l.style.opacity(), l.visible, l.t)
        })
        .collect();
    format!(
        "sel {} · base {} {:.1} {} below {} · {}",
        a.stack.sel,
        a.vol.as_ref().unwrap().name(),
        b.opacity,
        b.visible,
        b.below,
        layers.join(" | ")
    )
}

#[test]
fn layer_menu_rows_do_what_the_panel_keys_do() {
    use voxbox_core::action::Action as A;
    let shift = KeyModifiers::SHIFT;
    let none = KeyModifiers::NONE;
    let cases: &[(usize, A, KeyCode, KeyModifiers)] = &[
        (0, A::OpacityDown, KeyCode::Char('-'), none),
        (1, A::OpacityDown, KeyCode::Char('-'), none),
        (2, A::LayerOutline, KeyCode::Char('e'), none),
        (1, A::LayerRaise, KeyCode::Down, shift),
        (2, A::LayerLower, KeyCode::Up, shift),
        (0, A::LayerRaise, KeyCode::Down, shift),
        (1, A::LayerRemove, KeyCode::Char('d'), none),
        (2, A::LayerRemove, KeyCode::Delete, none),
        (1, A::LayerPromote, KeyCode::Char('m'), none),
        (0, A::LayerSelectNext, KeyCode::Down, none),
        (2, A::LayerSelectPrev, KeyCode::Up, none),
        (1, A::ToggleSelected, KeyCode::Char(' '), none),
    ];
    for &(sel, action, code, mods) in cases {
        let dir = tempfile::tempdir().unwrap();
        // the menu's row, with the layers panel closed
        let mut menu = stack_app(dir.path());
        menu.stack.sel = sel;
        let before = stack_state(&menu);
        assert!(menu.enabled(action), "{action:?} on selection {sel}");
        menu.act(action);
        // the panel's key, with the panel focused
        let mut panel = stack_app(dir.path());
        panel.stack.sel = sel;
        press(&mut panel, "L");
        assert!(panel.panels.meta_focus);
        key(&mut panel, code, mods);
        assert_eq!(stack_state(&menu), stack_state(&panel), "{action:?} on selection {sel}");
        assert_ne!(stack_state(&menu), before, "{action:?} on selection {sel} changed nothing");
        assert_eq!(menu.panels.meta, None, "the menu's row doesn't open the panel");
    }
    // the lookup table: the browser for tables, either way
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_app(dir.path());
    a.stack.sel = 2;
    a.act(A::LayerLut);
    assert!(matches!(a.files.picker.as_ref().map(|p| p.purpose), Some(Purpose::Lut(1))));
}

#[test]
fn layer_menu_rows_are_greyed_and_ticked_by_the_selection() {
    use voxbox_core::action::Action as A;
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_app(dir.path());
    let on = |a: &App, acts: &[A]| acts.iter().filter(|x| a.enabled(**x)).copied().collect::<Vec<_>>();
    let all = [
        A::LayerSelectPrev,
        A::LayerSelectNext,
        A::OpacityUp,
        A::OpacityDown,
        A::LayerOutline,
        A::LayerLut,
        A::LayerFollow,
        A::LayerRaise,
        A::LayerLower,
        A::LayerPromote,
        A::LayerRemove,
    ];
    // the base, first row, opaque: only down the list, fade it, raise it
    a.stack.sel = 0;
    assert_eq!(on(&a, &all), [A::LayerSelectNext, A::OpacityDown, A::LayerRaise]);
    // the scalar map (3D): it can become the base or go; no outline, table or volume to follow
    a.stack.sel = 1;
    assert_eq!(
        on(&a, &all),
        [
            A::LayerSelectPrev,
            A::LayerSelectNext,
            A::OpacityDown,
            A::LayerRaise,
            A::LayerLower,
            A::LayerPromote,
            A::LayerRemove
        ]
    );
    // the label map, last row, 60%: outline and table; it can't be the base
    a.stack.sel = 2;
    assert_eq!(
        on(&a, &all),
        [A::LayerSelectPrev, A::OpacityUp, A::OpacityDown, A::LayerOutline, A::LayerLut, A::LayerLower, A::LayerRemove]
    );
    assert_eq!(a.checked(A::LayerOutline), Some(false));
    a.act(A::LayerOutline);
    assert_eq!(a.checked(A::LayerOutline), Some(true));
    // no layers: nothing to do but fade the base
    let mut b = app_with(dir.path());
    assert_eq!(on(&b, &all), [A::OpacityDown]);
    b.act(A::OpacityDown);
    assert_eq!(on(&b, &all), [A::OpacityUp, A::OpacityDown]);
}

#[test]
fn panel_keys_that_cant_apply_stay_in_the_panel_except_f_and_m() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_app(dir.path());
    draw(&a, 140, 40);
    press(&mut a, "L");
    // the base on the first row, opaque: ↑ and + do nothing, rather than step a slice or zoom in
    let cursor = a.nav.cursor;
    press(&mut a, "Up +");
    assert_eq!(a.nav.cursor, cursor);
    assert!(a.layout.zoom.is_none());
    assert_eq!(a.stack.sel, 0);
    // e on the base: nothing (no key of the viewer either)
    let before = stack_state(&a);
    press(&mut a, "e d");
    assert_eq!(stack_state(&a), before);
    // m on the label map, which can't be the base: the viewer's m, the lightbox, as before
    a.stack.sel = 2;
    press(&mut a, "m");
    assert!(a.layout.lightbox.is_some());
}

#[test]
fn the_layer_menu_from_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_app(dir.path());
    a.panels.show_menu = true;
    a.stack.sel = 1;
    draw(&a, 140, 40);
    // M, then → to Layer; its rows show the panel's keys
    press(&mut a, "M");
    key(&mut a, KeyCode::Right, KeyModifiers::NONE);
    key(&mut a, KeyCode::Right, KeyModifiers::NONE);
    key(&mut a, KeyCode::Right, KeyModifiers::NONE);
    let text = draw(&a, 140, 40);
    assert!(text.contains("Remove layer") && text.contains("L d") && text.contains("L Tab"), "{text}");
    // R goes to Remove layer (the only row starting with it), Enter removes zstat
    press(&mut a, "R");
    key(&mut a, KeyCode::Enter, KeyModifiers::NONE);
    assert!(a.panels.menu.is_none());
    assert_eq!(a.stack.layers.len(), 1);
    assert!(a.stack.layers.list()[0].style.is_labels());
    // selecting from the menu with the panel closed says what is selected
    a.stack.sel = 0;
    a.act(voxbox_core::action::Action::LayerSelectNext);
    let flash = a.panels.flash.as_ref().map(|f| f.text.clone()).unwrap_or_default();
    assert_eq!(flash, "selected seg.nii · L shows the layers");
}

/// The footer message after a key or action, if any.
fn flash(a: &App) -> String {
    a.panels.flash.as_ref().map(|f| f.text.clone()).unwrap_or_default()
}

/// The panel's keys that mean something else in the viewer (`+ -`, `Space`, `f`, `m`), and the Layer menu's rows,
/// say in the footer what they did.
#[test]
fn panel_actions_say_what_they_did() {
    use voxbox_core::action::Action as A;
    let dir = tempfile::tempdir().unwrap();
    let mut a = stack_app(dir.path());
    press(&mut a, "L");
    // the base: + would zoom outside the panel; here it fades the base
    press(&mut a, "-");
    assert_eq!(flash(&a), "opacity 90% · base.nii");
    // Space would play outside the panel; here it hides the selected image
    press(&mut a, "Space");
    assert_eq!(flash(&a), "base.nii (the base) hidden");
    press(&mut a, "Space");
    // the label map: outline, and moving it in the stack
    a.stack.sel = 2;
    press(&mut a, "e");
    assert_eq!(flash(&a), "outline: boundaries only · seg.nii");
    press(&mut a, "e");
    assert_eq!(flash(&a), "filled labels · seg.nii");
    key(&mut a, KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(flash(&a), "seg.nii moved down the stack (drawn under more)");
    // the scalar map: m would open the lightbox outside the panel; here zstat becomes the base
    a.stack.sel = a.stack.layers.list().iter().position(|l| l.name() == "zstat.nii").unwrap() + 1;
    press(&mut a, "m");
    assert_eq!(flash(&a), "zstat.nii is now the base");
    assert!(a.layout.lightbox.is_none());
    // removing, from the menu's row with the panel closed
    press(&mut a, "Esc");
    a.stack.sel = 1;
    let name = a.selected().unwrap().name();
    a.act(A::LayerRemove);
    assert_eq!(flash(&a), format!("removed {name} · a adds a layer"));
    // v (anywhere) says it too
    a.stack.sel = 0;
    press(&mut a, "v");
    assert_eq!(flash(&a), "zstat.nii (the base) hidden");
}

/// A 4D layer that follows the base, pinned and freed with `f` in the panel (the zoom view's centring outside it).
#[test]
fn following_the_base_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let run = synth::write(&dir.path().join("run.nii"), &Spec::new([24, 28, 26, 3], DType::F32, aff), |i, _, _, t| {
        (i + t) as f64
    })
    .unwrap();
    load_layer(&mut a, LayerSpec::new(run, Kind::Scalar), true);
    press(&mut a, "L f");
    assert_eq!(flash(&a), "run.nii pinned to vol 0 (← → step it)");
    press(&mut a, "f");
    assert_eq!(flash(&a), "run.nii follows the base's volume");
}
