//! Snapshots: slices drawn to PNG, from the command line (`--snapshot`) and from the viewer (`S`).

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};

use voxbox_core::app::App;
use voxbox_core::render::Plane;
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::render::layer::{Kind, LayerSpec};
use voxbox_core::render::slice;
use voxbox_core::render::view::{Frame, Region};
use voxbox_core::snapshot::{self, View};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

/// A 24×28×26 phantom with anisotropic voxels (6 × 7 × 6.5 mm), written to `dir`.
fn phantom_file(dir: &Path, name: &str) -> std::path::PathBuf {
    let s = Spec::new([24, 28, 26, 1], DType::I16, synth::diag([24, 28, 26], [6.0, 7.0, 6.5]));
    synth::write_phantom(&dir.join(name), &s).unwrap()
}

fn app(dir: &Path) -> App {
    let p = phantom_file(dir, "phantom.nii");
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap()));
    a.host.snap_dir = dir.to_path_buf();
    a
}

fn view(plane: Plane, slice: Option<usize>, scale: u32) -> View {
    View { plane, slice, scale, radiological: false, lightbox: None, term: None }
}

fn key(a: &mut App, c: char) {
    a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

/// Draw a frame (half blocks: the test backend has no image protocol), as the viewer does before any key.
fn draw(a: &App, cols: u16, rows: u16) -> ratatui::buffer::Buffer {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    term.backend().buffer().clone()
}

/// The part of the slice a pane shows, and the size `S` saves it at.
fn expected(frame: Frame, region: Region, sx: f64, sy: f64) -> (Region, u32, (u32, u32)) {
    let part = Region {
        x0: region.x0.max(0.0),
        x1: region.x1.min(frame.w as f64),
        y0: region.y0.max(0.0),
        y1: region.y1.min(frame.h as f64),
    };
    let k = snapshot::view_scale(frame, region, part, sx, sy);
    let ((cw, ch), _) = snapshot::canvas(part, sx, sy, k);
    (part, k, (cw as u32, ch as u32))
}

#[test]
fn a_snapshot_is_the_slice_at_its_own_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path());
    // by default one pixel per voxel: axial 24 × 28 voxels of 6 × 7 mm -> 6 mm pixels: 24 × 32.67
    let spec = snapshot::Spec::parse("x.png").unwrap();
    let img = snapshot::render(&a, &View::of(&spec)).unwrap();
    assert_eq!(img.dimensions(), (24, 33));
    let img = snapshot::render(&a, &view(Plane::Axial, None, 4)).unwrap();
    assert_eq!(img.dimensions(), (24 * 4, (28.0 * 7.0 / 6.0 * 4.0_f64).round() as u32));

    // each voxel is a block of the slice's windowed value
    let img = snapshot::render(&a, &view(Plane::Coronal, Some(10), 3)).unwrap();
    let mut c = a.nav.cursor;
    c[Plane::Coronal.normal()] = 10;
    let s = slice::extract(a.vol.as_deref().unwrap(), Plane::Coronal, c, 0, false);
    assert_eq!(img.dimensions(), (24 * 3, (26.0 * 6.5 / 6.0 * 3.0_f64).round() as u32));
    for (x, y) in [(12, 13), (3, 20), (20, 5)] {
        let want = a.display.cmap.rgb(a.display.window.norm(s.px[y * s.w + x]).unwrap());
        let (px, py) = ((x * 3 + 1) as u32, ((y as f64 + 0.5) * img.height() as f64 / s.h as f64) as u32);
        assert_eq!(img.get_pixel(px, py).0, want, "voxel ({x}, {y})");
    }
    // a slice past the end is an error, not a clamp
    let e = snapshot::render(&a, &view(Plane::Axial, Some(26), 1)).unwrap_err();
    assert!(e.contains("slice=27: Axial has 26 slices"), "{e}");
}

#[test]
fn layers_are_drawn_over_the_slice() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path());
    let plain = snapshot::render(&a, &view(Plane::Axial, None, 2)).unwrap();
    let p = dir.path().join("phantom.nii");
    let spec = LayerSpec::parse(&format!("{}:cmap=hot,lo=100,hi=1000", p.display()), Kind::Scalar).unwrap();
    a.add_layer(spec, false);
    a.load_layers_now().unwrap();
    assert_eq!(a.stack.layers.len(), 1);
    let over = snapshot::render(&a, &view(Plane::Axial, None, 2)).unwrap();
    assert_eq!(over.dimensions(), plain.dimensions());
    assert_ne!(over, plain);

    a.add_layer(LayerSpec::parse("missing.nii.gz", Kind::Scalar).unwrap(), false);
    assert!(a.load_layers_now().is_err());
}

#[test]
fn s_saves_what_the_pane_shows_in_high_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path());
    key(&mut a, '2');
    // nothing drawn yet: nothing to save
    key(&mut a, 'S');
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.error), "{:?}", a.panels.flash);

    // half blocks: a few dozen pixels on screen, but the file is crisp voxels, 1024+ px
    draw(&a, 120, 40);
    key(&mut a, 'S');
    let p = dir.path().join("phantom_coronal_015.png");
    let img = image::open(&p).unwrap_or_else(|e| panic!("{e}: {:?}", a.panels.flash)).to_rgb8();
    let f = a.panels.flash.clone().unwrap();
    assert!(!f.error && f.text.contains("phantom_coronal_015.png"), "{}", f.text);
    let &(_, frame, region) = a.pointer.hits.borrow().shown.iter().find(|(p, ..)| *p == Plane::Coronal).unwrap();
    let (part, k, size) = expected(frame, region, 6.0, 6.5);
    assert_eq!((part.width(), part.height()), (24.0, 26.0), "the whole slice, without the margin");
    assert_eq!(img.dimensions(), size);
    assert!(size.0.max(size.1) >= 1024 && size.0 == 24 * k, "{size:?} at ×{k}");

    // each voxel is a block of its windowed colour; the crosshair is drawn over it
    let s = slice::extract(a.vol.as_deref().unwrap(), Plane::Coronal, a.nav.cursor, 0, false);
    let (cx, cy) = Plane::Coronal.cursor_xy(a.vol.as_ref().unwrap().canon.dims, a.nav.cursor, false);
    for (x, y) in [(3, 20), (20, 5), (5, 3)] {
        assert!(x != cx && y != cy);
        let want = a.display.cmap.rgb(a.display.window.norm(s.px[y * s.w + x]).unwrap());
        let (px, py) = ((x as f64 + 0.5) * k as f64, (y as f64 + 0.5) / s.h as f64 * img.height() as f64);
        assert_eq!(img.get_pixel(px as u32, py as u32).0, want, "voxel ({x}, {y})");
    }
    // in plane colours (the default): a coronal pane's lines are the sagittal (red) and axial (blue) slices
    assert!(a.display.plane_colors);
    let lines = a.display.cmap.cross_colors(Plane::Coronal, true);
    for c in lines {
        assert!(img.pixels().any(|p| p.0 == c), "the crosshair is part of what is shown");
    }
    key(&mut a, '#');
    key(&mut a, 'S');
    let img = image::open(dir.path().join("phantom_coronal_015-2.png")).unwrap().to_rgb8();
    assert!(!img.pixels().any(|p| lines.contains(&p.0)), "... and only when it is on");
    // plane colours off: one colour, the colour map's
    key(&mut a, '#');
    key(&mut a, 'P');
    key(&mut a, 'S');
    let img = image::open(dir.path().join("phantom_coronal_015-3.png")).unwrap().to_rgb8();
    assert!(img.pixels().any(|p| p.0 == a.display.cmap.crosshair()));
    assert!(!img.pixels().any(|p| lines.contains(&p.0)));

    // the message goes by itself
    a.tick(a.panels.flash.as_ref().unwrap().until);
    assert!(a.panels.flash.is_none());
}

#[test]
fn s_in_the_zoomed_view_saves_what_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path());
    for c in ['z', '+', '+', '+', '+', '+'] {
        key(&mut a, c);
    }
    draw(&a, 120, 40);
    key(&mut a, 'S');
    let p = dir.path().join("phantom_axial_014_zoom.png");
    let img = image::open(&p).unwrap_or_else(|e| panic!("{e}: {:?}", a.panels.flash));
    let &(_, frame, region) = a.pointer.hits.borrow().shown.first().unwrap();
    let (part, k, size) = expected(frame, region, 6.0, 7.0);
    assert!(part.width() < 24.0 && part.height() < 28.0, "zoomed in: only part of the slice");
    assert_eq!((img.width(), img.height()), size);
    assert!(size.0.max(size.1) >= 1024, "{size:?} at ×{k}");
}

#[test]
fn s_with_images_saves_at_least_the_screens_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path());
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
    // a big terminal: the pane has more pixels than VIEW_LONG
    draw(&a, 300, 120);
    key(&mut a, 'z');
    draw(&a, 300, 120);
    key(&mut a, 'S');
    let img = image::open(dir.path().join("phantom_axial_014_zoom.png"))
        .unwrap_or_else(|e| panic!("{e}: {:?}", a.panels.flash));
    let &(_, frame, region) = a.pointer.hits.borrow().shown.first().unwrap();
    let (_, _, size) = expected(frame, region, 6.0, 7.0);
    assert_eq!((img.width(), img.height()), size);
    assert!(img.height() as usize >= frame.ch * 9 / 10, "{} px for a {} px pane", img.height(), frame.ch);
    assert!(img.height() as f64 > snapshot::VIEW_LONG);
}

fn voxbox(args: &[&str]) -> (Vec<u8>, String, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_voxbox")).args(args).output().unwrap();
    (out.stdout, String::from_utf8(out.stderr).unwrap(), out.status.code().unwrap_or(-1))
}

#[test]
fn binary_writes_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let a = phantom_file(dir.path(), "a.nii");
    let b = phantom_file(dir.path(), "b.nii");
    let (a, b, d) = (a.to_str().unwrap(), b.to_str().unwrap(), dir.path().to_str().unwrap());

    let out = format!("{d}/out/cor.png:plane=coronal,slice=3,scale=2");
    let (_, err, code) = voxbox(&[a, "--snapshot", &out, "--cmap", "hot"]);
    assert_eq!(code, 0, "{err}");
    let img = image::open(format!("{d}/out/cor.png")).unwrap();
    assert_eq!((img.width(), img.height()), (48, 56));
    // one pixel per voxel by default
    let (_, err, code) = voxbox(&[a, "--snapshot", &format!("{d}/out/ax.png")]);
    assert_eq!(code, 0, "{err}");
    let img = image::open(format!("{d}/out/ax.png")).unwrap();
    assert_eq!((img.width(), img.height()), (24, 33));

    // several files: named after each
    let out = format!("{d}/qc/{{stem}}_{{plane}}_{{slice}}.png:plane=sagittal");
    let (_, err, code) = voxbox(&["--snapshot", &out, a, b]);
    assert_eq!(code, 0, "{err}");
    assert!(Path::new(&format!("{d}/qc/a_sagittal_013.png")).exists());
    assert!(Path::new(&format!("{d}/qc/b_sagittal_013.png")).exists());
    // ... or refused, rather than each overwriting the last
    let (_, err, code) = voxbox(&["--snapshot", &format!("{d}/one.png"), a, b]);
    assert_ne!(code, 0);
    assert!(err.contains("{stem}"), "{err}");

    // `-` into a pipe: the PNG itself
    let (png, err, code) = voxbox(&[a, "--snapshot", "-:plane=axial"]);
    assert_eq!(code, 0, "{err}");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

    let (_, err, code) = voxbox(&[a, "--snapshot", &format!("{d}/x.png:slice=99")]);
    assert_ne!(code, 0);
    assert!(err.contains("slice=99"), "{err}");
    let (_, _, code) = voxbox(&["--dump", "--snapshot", "x.png", a]);
    assert_ne!(code, 0);
}

/// A 20×16×30 RAS volume of 2 mm voxels holding data only in axial slices 5–24 (from 0), zero elsewhere.
fn padded_file(dir: &Path) -> std::path::PathBuf {
    let s = Spec::new([20, 16, 30, 1], DType::I16, synth::diag([20, 16, 30], [2.0, 2.0, 2.0]));
    synth::write(&dir.join("padded.nii"), &s, |x, y, z, _| if (5..=24).contains(&z) { (1 + x + y) as f64 } else { 0.0 })
        .unwrap()
}

#[test]
fn a_lightbox_spreads_its_slices_over_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = padded_file(dir.path());
    let vol = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    let lb = snapshot::Lightbox { n: Some(5), cols: None, full: false };
    let (slices, cols) = snapshot::lightbox_slices(&vol, Plane::Axial, 0, lb, None);
    assert_eq!(slices, vec![5, 10, 15, 19, 24], "first and last slices with data, evenly between");
    assert_eq!(cols, 3);
    // `full`: the empty ends too
    let (slices, _) = snapshot::lightbox_slices(&vol, Plane::Axial, 0, snapshot::Lightbox { full: true, ..lb }, None);
    assert_eq!((slices[0], slices[4]), (0, 29));
    // the other planes have data from edge to edge
    let (slices, _) = snapshot::lightbox_slices(&vol, Plane::Sagittal, 0, lb, None);
    assert_eq!((slices[0], slices[4]), (0, 19));
    // more than there are: every slice with data, once
    let (slices, _) = snapshot::lightbox_slices(&vol, Plane::Axial, 0, snapshot::Lightbox { n: Some(100), ..lb }, None);
    assert_eq!(slices, (5..=24).collect::<Vec<_>>());
    // told nothing: the default number
    let (slices, cols) = snapshot::lightbox_slices(&vol, Plane::Axial, 0, snapshot::Lightbox::default(), None);
    assert_eq!((slices.len(), cols), (20, 4));
    // in the terminal: as many as suit its size
    let (few, _) =
        snapshot::lightbox_slices(&vol, Plane::Axial, 0, snapshot::Lightbox::default(), Some(((40, 10), 2.0)));
    let (many, _) =
        snapshot::lightbox_slices(&vol, Plane::Axial, 0, snapshot::Lightbox::default(), Some(((200, 60), 2.0)));
    assert!(few.len() < many.len(), "{} vs {}", few.len(), many.len());
}

#[test]
fn a_lightbox_image_is_a_grid_of_tiles() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path());
    // axial tiles: 24 × 33 px (as one snapshot), 2 px apart and around
    let img = snapshot::lightbox_image(&a, Plane::Axial, &[2, 8, 14, 20, 25], 3, 1, false).unwrap();
    assert_eq!(img.dimensions(), (3 * (24 + 2) + 2, 2 * (33 + 2) + 2));
    // scale enlarges each tile, and the gaps with it
    let img = snapshot::lightbox_image(&a, Plane::Axial, &[2, 8], 2, 3, false).unwrap();
    assert_eq!(img.dimensions(), (2 * (72 + 3) + 3, (98 + 3) + 3));
    // a tile is the slice as `render` draws it (away from its number in the corner)
    let one = snapshot::render(&a, &view(Plane::Axial, Some(8), 1)).unwrap();
    let grid = snapshot::lightbox_image(&a, Plane::Axial, &[8], 1, 1, false).unwrap();
    for (x, y) in [(12, 16), (20, 30), (5, 25)] {
        assert_eq!(grid.get_pixel(x + 2, y + 2), one.get_pixel(x, y), "({x}, {y})");
    }
    assert!(snapshot::lightbox_image(&a, Plane::Axial, &[99], 1, 1, false).unwrap_err().contains("slice 100"));
}

#[test]
fn s_in_the_lightbox_saves_what_it_shows() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path());
    key(&mut a, 'm');
    draw(&a, 120, 40);
    let (tiles, cols) = {
        let h = a.pointer.hits.borrow();
        (h.tiles.len(), h.lb_cols as u32)
    };
    assert!(tiles > 1);
    key(&mut a, 'S');
    let path = dir.path().join("phantom_axial_lightbox.png");
    let img = image::open(&path).unwrap_or_else(|e| panic!("{e}: {:?}", a.panels.flash));
    // whole pixels per voxel, at least VIEW_LONG across
    let k = snapshot::lightbox_scale(a.vol.as_deref().unwrap(), Plane::Axial, cols as usize);
    assert!(img.width() as f64 >= snapshot::VIEW_LONG);
    assert_eq!(img.width(), cols * (24 * k + k.max(2)) + k.max(2));
}

#[test]
fn binary_writes_lightboxes() {
    let dir = tempfile::tempdir().unwrap();
    let a = phantom_file(dir.path(), "a.nii");
    let b = padded_file(dir.path());
    let (a, b, d) = (a.to_str().unwrap(), b.to_str().unwrap(), dir.path().to_str().unwrap());
    let out = format!("{d}/lb/{{stem}}_{{plane}}_{{slice}}.png:lightbox=6,cols=3");
    let (_, err, code) = voxbox(&["--snapshot", &out, a, b]);
    assert_eq!(code, 0, "{err}");
    let img = image::open(format!("{d}/lb/a_axial_lightbox.png")).unwrap();
    assert_eq!((img.width(), img.height()), (3 * (24 + 2) + 2, 2 * (33 + 2) + 2));
    assert!(Path::new(&format!("{d}/lb/padded_axial_lightbox.png")).exists());
    // `-` into a pipe: the PNG
    let (png, err, code) = voxbox(&[a, "--snapshot", "-:plane=sag,lightbox"]);
    assert_eq!(code, 0, "{err}");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let (_, err, code) = voxbox(&[a, "--snapshot", &format!("{d}/x.png:lightbox,slice=3")]);
    assert_ne!(code, 0);
    assert!(err.contains("can't be combined"), "{err}");
}
