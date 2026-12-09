//! The window box under the layers panel: fine steps, typed values, presets, the mouse, and its histogram.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use voxbox_core::app::{App, Meta, Track, WinField};
use voxbox_core::load::Msg;
use voxbox_core::render::cmap::{ColorMode, Window};
use voxbox_core::render::layer::{Kind, LayerSpec, Style};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Histogram, Volume};

fn open(p: &Path) -> Box<Volume> {
    Box::new(Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap())
}

fn app_with(dir: &Path) -> App {
    let s = Spec::new([24, 28, 26, 1], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    let mut base = open(&synth::write_phantom(&dir.join("base.nii"), &s).unwrap());
    base.path = "data/base.nii".into();
    let mut a = App::new("base.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(base);
    a
}

fn load_layer(a: &mut App, spec: LayerSpec) {
    a.add_layer(spec, false);
    for (path, id) in a.begin_layer_loads() {
        let v = Volume::open(&path, &Arc::new(AtomicU64::new(0))).map(Box::new);
        a.on_msg(match v {
            Ok(v) => Msg::LayerLoaded(id, v),
            Err(e) => Msg::LayerFailed(id, e),
        });
    }
}

/// A z-map (0 … 23 across x) and a segmentation over the base.
fn with_layers(dir: &Path) -> App {
    let mut a = app_with(dir);
    let aff = a.vol.as_ref().unwrap().canon.affine;
    let z = synth::write(&dir.join("zstat.nii"), &Spec::new([24, 28, 26, 1], DType::F32, aff), |i, _, _, _| i as f64)
        .unwrap();
    let seg =
        synth::write(&dir.join("seg.nii"), &Spec::new([24, 28, 26, 1], DType::U8, aff), |i, _, _, _| (i % 3) as f64)
            .unwrap();
    load_layer(&mut a, LayerSpec::parse(&format!("{}:lo=2,hi=10", z.display()), Kind::Scalar).unwrap());
    load_layer(&mut a, LayerSpec::new(seg, Kind::Auto));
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
            "Left" => KeyCode::Left,
            "Right" => KeyCode::Right,
            "Tab" => KeyCode::Tab,
            "Esc" => KeyCode::Esc,
            "Enter" => KeyCode::Enter,
            "Backspace" => KeyCode::Backspace,
            s => KeyCode::Char(s.chars().next().unwrap()),
        };
        key(a, code, KeyModifiers::NONE);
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

fn mouse(a: &mut App, kind: MouseEventKind, col: u16, row: u16) {
    a.handle_mouse(MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE });
}

/// Open the layers panel, draw, and Tab from the list to the window box.
fn focus_box(a: &mut App) {
    press(a, "L");
    draw(a, 160, 40);
    press(a, "Tab");
    assert!(a.win_focused(), "Tab from the list goes to the window box");
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

fn layer_window(a: &App, i: usize) -> Window {
    let Style::Scalar { window, .. } = a.stack.layers.list()[i].style else { panic!("not scalar") };
    window
}

#[test]
fn tab_reaches_the_box_and_arrows_step_finely_or_coarsely() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    focus_box(&mut a);
    let w0 = a.display.window;
    // lo: ↑ 1% of the width, ⇧↓ 10%
    press(&mut a, "Up");
    assert!(
        close(a.display.window.lo, w0.lo + 0.01 * w0.width()) && a.display.window.hi == w0.hi,
        "{w0:?} → {:?}",
        a.display.window
    );
    let w1 = a.display.window;
    key(&mut a, KeyCode::Down, KeyModifiers::SHIFT);
    assert!(close(a.display.window.lo, w1.lo - 0.1 * w1.width()), "{w1:?} → {:?}", a.display.window);
    // →→→: width, scaled around the centre
    press(&mut a, "Right Right Right");
    assert_eq!(a.winbox.edit.field, WinField::Width);
    let w2 = a.display.window;
    press(&mut a, "Up");
    assert!(
        close(a.display.window.width(), w2.width() * 1.01) && close(a.display.window.center(), w2.center()),
        "{:?}",
        a.display.window
    );
    // → wraps to lo; ← back to width
    press(&mut a, "Right");
    assert_eq!(a.winbox.edit.field, WinField::Lo);
    press(&mut a, "Left");
    assert_eq!(a.winbox.edit.field, WinField::Width);
    // Esc: back to the list (the panel keeps the focus); Tab from the box: the panes
    press(&mut a, "Esc");
    assert!(!a.win_focused() && a.panels.meta_focus && a.panels.meta == Some(Meta::Layers));
    press(&mut a, "Tab Tab");
    assert!(!a.panels.meta_focus, "box → panes");
}

#[test]
fn a_typed_value_sets_the_field_exactly_and_bad_ones_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    focus_box(&mut a);
    let hi = a.display.window.hi;
    press(&mut a, "1 2 5 . 5");
    assert_eq!(a.winbox.edit.typing.as_deref(), Some("125.5"));
    assert!(draw(&a, 160, 40).contains("[lo 125.5▏]"), "shown in the field as typed");
    press(&mut a, "Enter");
    assert_eq!((a.display.window.lo, a.display.window.hi), (125.5, hi));
    assert!(a.winbox.edit.typing.is_none());
    // lo at or above hi: refused, the text stays to be fixed, and the box says why
    press(&mut a, "9 9 9 9 9 Enter");
    assert_eq!(a.display.window.lo, 125.5);
    assert!(a.winbox.edit.note.as_deref().is_some_and(|n| n.starts_with("lo must be below hi")), "{:?}", a.winbox.edit);
    assert!(draw(&a, 160, 40).contains("lo must be below hi"));
    // Esc drops the text (the box keeps the focus); a second Esc leaves the box
    press(&mut a, "Esc");
    assert!(a.winbox.edit.typing.is_none() && a.win_focused());
    // Enter starts from the current value: Backspace edits it
    press(&mut a, "Right Right Enter");
    assert_eq!(a.winbox.edit.field, WinField::Center);
    let c = a.winbox.edit.typing.clone().unwrap();
    assert_eq!(c.parse::<f32>().unwrap(), a.display.window.center());
    press(&mut a, "Backspace");
    a.winbox.edit.typing = Some("300".into());
    let width = a.display.window.width();
    press(&mut a, "Enter");
    assert!(
        close(a.display.window.center(), 300.0) && close(a.display.window.width(), width),
        "{:?}",
        a.display.window
    );
    // a width of 0, and text that isn't a number
    press(&mut a, "Right 0 Enter");
    assert!(a.winbox.edit.note.as_deref().is_some_and(|n| n.contains("above 0")));
    press(&mut a, "Esc - - Enter");
    assert!(a.winbox.edit.note.as_deref().is_some_and(|n| n.starts_with("not a number")));
}

#[test]
fn presets_and_the_selected_layer() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = with_layers(dir.path());
    focus_box(&mut a);
    let v = a.vol.as_ref().unwrap();
    let (range, minmax) = (v.range, v.minmax);
    press(&mut a, "f");
    assert_eq!((a.display.window.lo, a.display.window.hi), minmax);
    press(&mut a, "r");
    assert_eq!((a.display.window.lo, a.display.window.hi), range);
    // the overlay: the box edits its window, not the base's
    press(&mut a, "Esc Down Tab");
    assert_eq!(a.stack.sel, 1);
    assert!(a.win_focused());
    let text = draw(&a, 160, 40);
    assert!(text.contains("window · zstat.nii"), "{text}");
    let base = a.display.window;
    press(&mut a, "3 Enter");
    assert_eq!(layer_window(&a, 0).lo, 3.0);
    assert_eq!(a.display.window, base);
    // a label map has no window: the box says so, and its keys do nothing to it (d can't remove it from here)
    press(&mut a, "Esc Down Tab");
    assert_eq!(a.stack.sel, 2);
    let text = draw(&a, 160, 40);
    assert!(text.contains("a label map has no window"), "{text}");
    let n = a.stack.layers.len();
    press(&mut a, "Up 5 Enter d");
    assert_eq!(a.stack.layers.len(), n);
    assert!(a.winbox.edit.typing.is_none());
}

#[test]
fn the_mouse_drags_the_ends_and_the_band_and_the_wheel_nudges() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    press(&mut a, "L");
    draw(&a, 160, 40);
    let hit = a.pointer.hits.borrow().win.clone().expect("the box is drawn");
    let t = hit.track.expect("a track");
    let w0 = a.display.window;
    // press on the lo handle and drag it right: lo follows, hi stays
    let lc = t.col_of(w0.lo);
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), lc, t.rect.y + 2);
    assert!(a.win_focused(), "a click focuses the box");
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), lc + 5, t.rect.y + 2);
    assert!(close(a.display.window.lo, t.value_at(lc + 5)) && a.display.window.hi == w0.hi, "{:?}", a.display.window);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), lc + 5, t.rect.y + 2);
    // the band between the ends moves the whole window
    draw(&a, 160, 40);
    let t = a.pointer.hits.borrow().win.as_ref().unwrap().track.unwrap();
    let w1 = a.display.window;
    let mid = t.col_of(w1.center());
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), mid, t.rect.y);
    mouse(&mut a, MouseEventKind::Drag(MouseButton::Left), mid - 3, t.rect.y);
    mouse(&mut a, MouseEventKind::Up(MouseButton::Left), mid - 3, t.rect.y);
    assert!(
        close(a.display.window.width(), w1.width()) && a.display.window.center() < w1.center(),
        "{w1:?} → {:?}",
        a.display.window
    );
    // the wheel over a field nudges it by the fine step; a click selects the field
    draw(&a, 160, 40);
    let hi = a.pointer.hits.borrow().win.as_ref().unwrap().fields.iter().find(|f| f.0 == WinField::Hi).unwrap().1;
    let w2 = a.display.window;
    mouse(&mut a, MouseEventKind::ScrollUp, hi.x + 1, hi.y);
    assert!(
        close(a.display.window.hi, w2.hi + 0.01 * w2.width()) && a.display.window.lo == w2.lo,
        "{:?}",
        a.display.window
    );
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), hi.x + 1, hi.y);
    assert_eq!(a.winbox.edit.field, WinField::Hi);
    // …and clicking the selected field again starts typing in it
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), hi.x + 1, hi.y);
    assert!(a.winbox.edit.typing.is_some());
}

#[test]
fn the_header_window_opens_the_box_and_footer_hints_are_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    draw(&a, 160, 40);
    let r = a.pointer.hits.borrow().header_window.expect("the header's window is a button");
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(a.panels.meta, Some(Meta::Layers));
    assert!(a.win_focused());
    let text = draw(&a, 160, 40);
    assert!(text.lines().last().unwrap().contains("nudge 1%"), "{text}");
    // the footer's ↑ is a button: a click nudges like the key
    let right = a
        .pointer
        .hits
        .borrow()
        .keys
        .iter()
        .find(|k| k.0.y == 39 && k.1.code == KeyCode::Up && k.1.modifiers.is_empty())
        .unwrap()
        .0;
    let w0 = a.display.window;
    mouse(&mut a, MouseEventKind::Down(MouseButton::Left), right.x, right.y);
    assert!(close(a.display.window.lo, w0.lo + 0.01 * w0.width()), "{:?}", a.display.window);
}

#[test]
fn the_box_shrinks_then_goes_on_a_short_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with(dir.path());
    press(&mut a, "L");
    // from tall to short: the whole box, then the compact one (fields only), then none
    let mut seen = Vec::new();
    for rows in (8..=40).rev() {
        draw(&a, 120, rows);
        let h = a.pointer.hits.borrow().win.clone();
        let kind = match h {
            Some(w) if w.area.height == voxbox_core::ui::window::FULL => {
                assert!(w.track.is_some());
                1
            }
            Some(w) => {
                assert_eq!(w.area.height, voxbox_core::ui::window::COMPACT);
                assert!(w.track.is_none() && w.fields.len() == 4);
                2
            }
            None => 3,
        };
        if seen.last() != Some(&kind) {
            seen.push(kind);
        }
    }
    assert_eq!(seen, [1, 2, 3]);
    // with no box, Tab skips it
    draw(&a, 120, 8);
    press(&mut a, "Tab");
    assert!(!a.win_focused());
}

#[test]
fn histogram_counts_and_track_columns() {
    let h = Histogram { axis: (0.0, 10.0), bins: vec![1; 10] };
    assert_eq!(h.count(0.0, 10.0), 10);
    assert_eq!(h.count(2.0, 4.0), 2);
    assert_eq!(h.count(-5.0, 0.4), 0);
    assert_eq!(h.count(5.0, 5.0), 0);
    let t = Track { rect: Rect::new(10, 0, 20, 3), axis: (0.0, 100.0) };
    for c in 10..30 {
        assert_eq!(t.col_of(t.value_at(c)), c);
    }
    assert_eq!(t.col_of(-50.0), 10);
    assert_eq!(t.col_of(500.0), 29);
    // heights: square roots, scaled to two rows of eighths; any count shows
    let h = Histogram { axis: (0.0, 100.0), bins: (0..100).map(|i| if i < 5 { 400 } else { 1 }).collect() };
    let cols = voxbox_core::ui::window::columns(&h, &t);
    assert_eq!(cols[0], 16);
    assert!(cols[10..].iter().all(|&c| c == 1), "{cols:?}");
}

#[test]
fn the_volume_histogram_leaves_out_zeros() {
    let dir = tempfile::tempdir().unwrap();
    let a = app_with(dir.path());
    let v = a.vol.as_ref().unwrap();
    let h = v.histogram(0).unwrap();
    assert!(h.axis.0 > 0.0 && h.axis.1 <= v.minmax.1, "{:?}", h.axis);
    assert!(h.bins.iter().sum::<u32>() > 0);
}

#[test]
fn snapshot_window_box() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = with_layers(dir.path());
    focus_box(&mut a);
    // the box and the footer (the panel above shows absolute folders, which differ per machine)
    let text = draw(&a, 120, 40);
    let r = a.pointer.hits.borrow().win.as_ref().unwrap().area;
    let lines: Vec<&str> = text.lines().collect();
    let cut = |l: &str| l.chars().skip(r.x as usize).take(r.width as usize).collect::<String>();
    let mut out: Vec<String> = lines[r.y as usize..r.bottom() as usize].iter().map(|l| cut(l)).collect();
    out.push(lines.last().unwrap().to_string());
    insta::assert_snapshot!(out.join("\n"));
}
