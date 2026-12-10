//! Key handling and whole-frame snapshots (text only: the image cells show as half blocks, so these pin layout,
//! titles, labels and status lines; image content is covered by tests/vol.rs).

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};

use voxbox_core::app::{App, At, Startup};
use voxbox_core::load::{Loading, Msg};
use voxbox_core::render::Plane;
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

fn phantom(nt: usize) -> Box<Volume> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Spec::new([24, 28, 26, nt], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    s.descrip = "test phantom".into();
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    // a stable path for snapshots (the temp directory differs per run)
    v.path = "data/phantom.nii".into();
    Box::new(v)
}

fn app(nt: usize) -> App {
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(phantom(nt));
    a
}

fn press(a: &mut App, keys: &str) {
    for k in keys.split_whitespace() {
        let code = match k {
            "Tab" => KeyCode::Tab,
            "BackTab" => KeyCode::BackTab,
            "Up" => KeyCode::Up,
            "Down" => KeyCode::Down,
            "Left" => KeyCode::Left,
            "Right" => KeyCode::Right,
            "PgUp" => KeyCode::PageUp,
            "PgDn" => KeyCode::PageDown,
            "Home" => KeyCode::Home,
            "End" => KeyCode::End,
            "Enter" => KeyCode::Enter,
            "Esc" => KeyCode::Esc,
            "Backspace" => KeyCode::Backspace,
            s => KeyCode::Char(s.chars().next().unwrap()),
        };
        a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

fn frame(a: &App, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    (0..rows)
        .map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn pane_focus_hide_and_maximise() {
    let mut a = app(1);
    assert_eq!(a.nav.active, Plane::Axial);
    press(&mut a, "Tab");
    assert_eq!(a.nav.active, Plane::Coronal);
    press(&mut a, "BackTab BackTab");
    assert_eq!(a.nav.active, Plane::Sagittal);

    // hide sagittal: focus moves on, sagittal is skipped by Tab
    press(&mut a, "x");
    assert_eq!(a.nav.visible, [true, true, false]);
    assert_eq!(a.nav.active, Plane::Axial);
    press(&mut a, "Tab Tab");
    assert_eq!(a.nav.active, Plane::Axial);
    // the last visible pane can't be hidden
    press(&mut a, "x x x");
    assert_eq!(a.nav.visible.iter().filter(|v| **v).count(), 1);
    // focusing a hidden pane by number shows it
    press(&mut a, "3");
    assert!(a.nav.visible[2]);
    assert_eq!(a.nav.active, Plane::Sagittal);
    press(&mut a, "X");
    assert_eq!(a.nav.visible, [true; 3]);

    // maximise follows focus; Tab cycles all planes while maximised
    press(&mut a, "1 z");
    assert_eq!(a.shown(), [Plane::Axial]);
    press(&mut a, "Tab");
    assert_eq!(a.shown(), [Plane::Coronal]);
    press(&mut a, "Enter");
    assert_eq!(a.shown(), Plane::ALL);
}

#[test]
fn stepping_moves_the_shared_cursor_and_clamps() {
    let mut a = app(5);
    assert_eq!(a.nav.cursor, [12, 14, 13]);
    press(&mut a, "Up Up Up");
    assert_eq!(a.nav.cursor, [12, 14, 16]); // axial steps S
    press(&mut a, "2 Down");
    assert_eq!(a.nav.cursor, [12, 13, 16]); // coronal steps A
    press(&mut a, "3 PgUp PgUp PgUp");
    assert_eq!(a.nav.cursor[0], 23); // sagittal steps R, clamped
    press(&mut a, "Home");
    assert_eq!(a.nav.cursor[0], 0);
    press(&mut a, "End");
    assert_eq!(a.nav.cursor[0], 23);
    press(&mut a, "Right Right Right");
    assert_eq!(a.nav.t, 3);
    press(&mut a, "]");
    assert_eq!(a.nav.t, 4);
    press(&mut a, "[ Left");
    assert_eq!(a.nav.t, 0);
}

#[test]
fn hjkl_moves_the_cursor_in_the_active_pane_as_drawn() {
    let mut a = app(5);
    assert_eq!(a.nav.cursor, [12, 14, 13]);
    // axial: screen x is canonical x (L→R), screen y runs down from A to P
    press(&mut a, "l l");
    assert_eq!(a.nav.cursor, [14, 14, 13]);
    press(&mut a, "h");
    assert_eq!(a.nav.cursor, [13, 14, 13]);
    press(&mut a, "j j j");
    assert_eq!(a.nav.cursor, [13, 11, 13], "j moves down the screen: posterior");
    press(&mut a, "k");
    assert_eq!(a.nav.cursor, [13, 12, 13]);
    // coronal: up the screen is superior
    press(&mut a, "2 k k");
    assert_eq!(a.nav.cursor, [13, 12, 15]);
    // sagittal: right on the screen is anterior
    press(&mut a, "3 l j");
    assert_eq!(a.nav.cursor, [13, 13, 14]);
    // clamped at the slice edges; the slice itself never moves
    for _ in 0..40 {
        press(&mut a, "l k");
    }
    assert_eq!(a.nav.cursor, [13, 27, 25]);
    for _ in 0..40 {
        press(&mut a, "h j");
    }
    assert_eq!(a.nav.cursor, [13, 0, 0]);
    // radiological: the axial image is mirrored, so l (still right on screen) is towards the patient's left
    press(&mut a, "1 R");
    let x = a.nav.cursor[0];
    press(&mut a, "l");
    assert_eq!(a.nav.cursor[0], x - 1);
    press(&mut a, "h h");
    assert_eq!(a.nav.cursor[0], x + 1);
    // h and l no longer step volumes; the arrows still do
    assert_eq!(a.nav.t, 0);
    press(&mut a, "Right");
    assert_eq!(a.nav.t, 1);
    // Ctrl/Alt chords are not cursor keys
    let k = a.nav.cursor;
    a.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT));
    a.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert_eq!(a.nav.cursor, k);
    // J is the sidecar panel now
    press(&mut a, "J");
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Sidecar));
}

#[test]
fn hjkl_in_the_zoom_view_pans_to_keep_the_crosshair_on_screen() {
    let mut a = app(1);
    press(&mut a, "z");
    drawn(&a);
    for _ in 0..8 {
        press(&mut a, "+");
        drawn(&a);
    }
    let start = main_view(&a).region;
    assert!(start.width() < 24.0 && start.height() < 28.0, "zoomed in on both axes: {start:?}");
    let cur = |a: &App| {
        let (x, y) = Plane::Axial.cursor_xy(a.vol.as_ref().unwrap().canon.dims, a.nav.cursor, a.display.radiological);
        (x as f64 + 0.5, y as f64 + 0.5)
    };
    let inside = |r: voxbox_core::app::ViewHit, (x, y): (f64, f64)| {
        let r = r.region;
        x - 0.5 >= r.x0 - 1e-9 && x + 0.5 <= r.x1 + 1e-9 && y - 0.5 >= r.y0 - 1e-9 && y + 0.5 <= r.y1 + 1e-9
    };
    for keys in ["l", "j", "h", "k"] {
        for _ in 0..30 {
            press(&mut a, keys);
            drawn(&a);
            assert!(inside(main_view(&a), cur(&a)), "{keys}: {:?} {:?}", cur(&a), main_view(&a).region);
        }
    }
    assert_ne!(main_view(&a).region, start, "the view followed the cursor");
    // a move that stays in view leaves the view alone
    press(&mut a, "f");
    drawn(&a);
    let r = main_view(&a).region;
    press(&mut a, "l");
    drawn(&a);
    assert_eq!(main_view(&a).region, r);
}

#[test]
fn help_closes_on_any_key_and_q_quits() {
    let mut a = app(1);
    press(&mut a, "?");
    assert!(a.panels.show_help);
    // any key but the scrolling ones (↑↓ PgUp PgDn Home End: see `help_scrolls_when_it_does_not_fit`)
    press(&mut a, "x");
    assert!(!a.panels.show_help);
    assert!(a.nav.visible.iter().all(|v| *v), "key that closes help is not applied");
    press(&mut a, "q");
    assert!(a.req.quit);
}

#[test]
fn snapshot_three_panes() {
    insta::assert_snapshot!(frame(&app(1), 100, 30));
}

#[test]
fn snapshot_tall_terminal_uses_grid() {
    insta::assert_snapshot!(frame(&app(1), 80, 60));
}

#[test]
fn snapshot_hidden_coronal() {
    let mut a = app(1);
    press(&mut a, "2 x");
    insta::assert_snapshot!(frame(&a, 100, 30));
}

#[test]
fn snapshot_zoom_view_sagittal_4d() {
    let mut a = app(8);
    press(&mut a, "3 z Up Right Right Right");
    insta::assert_snapshot!(frame(&a, 100, 30));
}

#[test]
fn snapshot_help() {
    let mut a = app(1);
    press(&mut a, "?");
    insta::assert_snapshot!(frame(&a, 100, 30));
}

/// On a small terminal (80×24, ssh's default) help doesn't fit: it scrolls, says so, and the last key is reachable.
#[test]
fn help_scrolls_when_it_does_not_fit() {
    let mut a = app(1);
    press(&mut a, "?");
    let top = frame(&a, 80, 24);
    assert!(top.contains("↓ more") && !top.contains("↑ more"), "{top}");
    assert!(top.contains("↑↓ PgUp PgDn wheel scroll"), "{top}");
    assert!(!top.contains("q  Ctrl-C"), "the last row is below the box at first:\n{top}");

    // the scrolling keys scroll rather than close it
    press(&mut a, "Down");
    assert!(a.panels.show_help);
    press(&mut a, "End");
    let end = frame(&a, 80, 24);
    assert!(a.panels.show_help);
    assert!(end.contains("q  Ctrl-C") && end.contains("↑ more") && !end.contains("↓ more"), "{end}");

    // the wheel scrolls too
    press(&mut a, "Home");
    let wheel = |a: &mut App, kind| {
        a.handle_mouse(voxbox_core::input::MouseEvent { kind, column: 40, row: 12, modifiers: KeyModifiers::NONE })
    };
    wheel(&mut a, voxbox_core::input::MouseEventKind::ScrollDown);
    assert!(a.panels.help_scroll > 0 && a.panels.show_help);
    wheel(&mut a, voxbox_core::input::MouseEventKind::ScrollUp);
    assert_eq!(a.panels.help_scroll, 0);

    // any other key closes it, and opening it again starts at the top
    press(&mut a, "End x");
    assert!(!a.panels.show_help);
    press(&mut a, "?");
    assert_eq!(a.panels.help_scroll, 0);
    // q still quits from help
    press(&mut a, "q");
    assert!(a.req.quit);
}

/// Where help fits, nothing changes: no markers, the usual hint, and the scrolling keys do nothing harmful.
#[test]
fn help_that_fits_does_not_scroll() {
    let mut a = app(1);
    press(&mut a, "?");
    let text = frame(&a, 160, 60);
    assert!(
        !text.contains("↓ more") && !text.contains("↑ more") && text.contains("click a key in the footer"),
        "{text}"
    );
    press(&mut a, "End");
    assert_eq!(a.panels.help_scroll, 0);
    assert!(a.panels.show_help);
}

#[test]
fn snapshot_about() {
    let mut a = app(1);
    a.panels.show_about = true;
    // the version (with its commit) changes with every commit: keep the box's edge where it is without it
    let name = format!("voxbox {}", voxbox_core::VERSION);
    let text = frame(&a, 100, 30)
        .lines()
        .map(|l| match l.find(&name) {
            Some(i) => {
                let run = name.len() + l[i + name.len()..].chars().take_while(|&c| c == ' ').count();
                format!("{}{:<run$}{}", &l[..i], "voxbox <version>", &l[i + run..])
            }
            None => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    insta::assert_snapshot!(text);
}

#[test]
fn snapshot_error() {
    let mut a = App::new("missing.nii.gz".into(), ColorMode::TrueColor, 2.0);
    a.error = Some("missing.nii.gz: No such file or directory (os error 2)".into());
    insta::assert_snapshot!(frame(&a, 100, 20));
}

fn with_iterm2(a: &mut App) {
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::term::gfx(picker)), None);
}

/// Cells that start an iTerm2 inline image, with the image's pixel size.
fn images(a: &App, cols: u16, rows: u16) -> Vec<(u16, u16, String)> {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    let mut out = Vec::new();
    for y in 0..rows {
        for x in 0..cols {
            let s = buf[(x, y)].symbol();
            if let Some(i) = s.find("]1337;File=") {
                let w = s[i..].split(';').find(|p| p.starts_with("width=")).unwrap().to_string();
                out.push((x, y, w));
            }
        }
    }
    out
}

#[test]
fn graphics_mode_sends_one_image_per_pane_and_toggles() {
    let mut a = app(1);
    with_iterm2(&mut a);
    assert!(a.graphics().is_some());
    let imgs = images(&a, 120, 40);
    assert_eq!(imgs.len(), 3, "{imgs:?}");
    // images sit inside the panes, clear of the label margin (border + 1 cell)
    assert!(imgs.iter().all(|(x, y, _)| *x >= 2 && *y >= 3));
    // header and footer say what is drawing
    let text = frame(&a, 120, 40);
    assert!(text.lines().next().unwrap().contains("iTerm2"), "{text}");
    assert!(frame(&a, 200, 40).lines().last().unwrap().contains("g half-blocks"), "{text}");

    // g switches to half blocks (and asks for a full redraw so the images are cleared)
    press(&mut a, "g");
    assert!(a.graphics().is_none());
    assert!(std::mem::take(&mut a.req.clear));
    assert!(images(&a, 120, 40).is_empty());
    press(&mut a, "g");
    assert_eq!(images(&a, 120, 40).len(), 3);

    // closing help over images asks for a full redraw; crisp voxels by default, s toggles bilinear
    press(&mut a, "? Esc");
    assert!(a.req.clear && !a.req.quit);
    assert!(!a.display.smooth);
    press(&mut a, "s");
    assert!(a.display.smooth);
    assert!(frame(&a, 200, 40).lines().next().unwrap().contains("919 bilinear"));
    press(&mut a, "s");
    // zoom view: the big view and the overview thumbnail
    press(&mut a, "z");
    assert_eq!(images(&a, 120, 40).len(), 2);
}

#[test]
fn without_graphics_g_does_nothing() {
    let mut a = app(1);
    press(&mut a, "g");
    assert!(a.graphics().is_none() && !a.req.clear);
}

/// The symbol of every cell that starts an image (iTerm2 or sixel) in a completed frame, in reading order.
/// (The frame, not the backend: cells an image covers are skipped when flushing, so the backend keeps stale ones.)
fn image_cells(buf: &ratatui::buffer::Buffer) -> Vec<String> {
    let a = buf.area;
    (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .map(|(x, y)| buf[(x, y)].symbol().to_string())
        .filter(|s| s.contains("]1337;File=") || s.contains("\x1bP"))
        .collect()
}

#[test]
fn stepping_redraws_images_in_place_without_erasing_first() {
    use ratatui_image::picker::{Picker, ProtocolType};
    for proto in [ProtocolType::Iterm2, ProtocolType::Sixel] {
        let mut a = app(3);
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(proto);
        a.set_gfx(Some(voxbox::term::gfx(picker)), None);
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let mut draw = |a: &App| image_cells(term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap().buffer);
        let erases = |cells: &[String]| cells.iter().filter(|s| s.starts_with("\x1b[")).count();

        // first time on screen: each image erases its area (the cells held text before)
        let first = draw(&a);
        assert_eq!((first.len(), erases(&first)), (3, 3), "{proto:?}");
        // stepping slices / volumes: same size and place, so drawn straight over the old image (no blank frame)
        for k in ["Up", "Right", "s"] {
            press(&mut a, k);
            let cells = draw(&a);
            assert_eq!((cells.len(), erases(&cells)), (3, 0), "{proto:?} after {k}");
        }
        // layout change: the image moves and grows over cells that held borders/text, so erase again
        press(&mut a, "z");
        let cells = draw(&a);
        assert_eq!((cells.len(), erases(&cells)), (2, 2), "{proto:?} after zoom");
        press(&mut a, "Up");
        let cells = draw(&a);
        assert_eq!(erases(&cells), 0, "{proto:?} step while zoomed");
    }
}

fn draw_once(a: &App, cols: u16, rows: u16) -> String {
    frame(a, cols, rows)
}

#[test]
fn metadata_panel_focus_scroll_and_close() {
    let mut a = app(1);
    press(&mut a, "i");
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Header));
    assert!(a.panels.meta_focus);
    let text = draw_once(&a, 140, 30);
    assert!(text.contains("Orientation") && text.contains("LAS → RAS from the sform"), "{text}");
    // focused panel: arrows scroll it (not the slices), clamped to the content
    let k = a.nav.cursor;
    press(&mut a, "Down Down Down");
    assert_eq!(a.nav.cursor, k);
    assert_eq!(a.panels.meta_scroll[0], 3);
    press(&mut a, "End");
    let max = a.pointer.hits.borrow().panel_max;
    assert!(max > 3 && a.panels.meta_scroll[0] == max, "{max} {:?}", a.panels.meta_scroll);
    press(&mut a, "Home");
    assert_eq!(a.panels.meta_scroll[0], 0);
    // Tab: panes, then back to the panel
    press(&mut a, "Tab");
    assert!(!a.panels.meta_focus);
    press(&mut a, "Up");
    assert_ne!(a.nav.cursor, k, "arrows step slices again");
    press(&mut a, "Tab Tab Tab");
    assert!(a.panels.meta_focus);
    // J switches the panel to the sidecar tab (the phantom has none)
    press(&mut a, "J");
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Sidecar));
    assert!(draw_once(&a, 140, 30).contains("No JSON sidecar"));
    // clicking a tab on the panel's top border switches to it, and focuses the panel
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    press(&mut a, "Tab");
    assert!(!a.panels.meta_focus);
    let tabs = a.pointer.hits.borrow().panel_tabs.clone();
    let at = |m| tabs.iter().find(|t| t.0 == m).unwrap().1;
    let h = at(voxbox_core::app::Meta::Header);
    mouse(&mut a, K::Down(MouseButton::Left), h.x + 1, h.y);
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Header));
    assert!(a.panels.meta_focus);
    let text = draw_once(&a, 140, 30);
    assert!(text.contains("Orientation"), "{text}");
    let s = at(voxbox_core::app::Meta::Sidecar);
    mouse(&mut a, K::Down(MouseButton::Left), s.x + s.width - 1, s.y);
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Sidecar));
    // a click on the border past the tabs leaves the tab alone
    let last = at(voxbox_core::app::Meta::Layers);
    mouse(&mut a, K::Down(MouseButton::Left), last.x + last.width + 3, last.y);
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Sidecar));
    // Esc closes the panel instead of quitting
    press(&mut a, "Esc");
    assert!(a.panels.meta.is_none() && !a.req.quit);
    // with nothing left to close, Esc says how to quit instead of quitting
    press(&mut a, "Esc");
    assert!(!a.req.quit);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.text.contains("q quits")));
    press(&mut a, "q");
    assert!(a.req.quit);
}

#[test]
fn sidecar_panel_shows_key_fields() {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([8, 8, 8, 4], DType::I16, synth::diag([8, 8, 8], [3.0; 3]));
    let p = synth::write_phantom(&dir.path().join("sub-01_task-x_bold.nii"), &s).unwrap();
    std::fs::write(
        dir.path().join("sub-01_task-x_bold.json"),
        r#"{"RepetitionTime": 0.8, "EchoTime": 0.037, "SliceTiming": [0, 0.4, 0.1, 0.5, 0.2, 0.6, 0.3, 0.7], "Nested": {"A": 1}}"#,
    )
    .unwrap();
    let v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    let mut a = App::new("x".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(v));
    press(&mut a, "J");
    let text = draw_once(&a, 150, 40);
    assert!(text.contains("Key fields"), "{text}");
    assert!(text.contains("0.8 s (800 ms)"), "{text}");
    assert!(text.contains("8 values, 0 … 0.7 s, 8 distinct"), "{text}");
    assert!(text.contains("All fields (4)") && text.contains("  A "), "{text}");
    assert!(text.lines().next().unwrap().contains("json 4"), "{text}");
}

#[test]
fn window_level_colormap_and_radiological_keys() {
    use voxbox_core::render::cmap::Colormap;
    let mut a = app(1);
    let w0 = a.display.window;
    press(&mut a, "w");
    assert!(
        (a.display.window.width() - w0.width() * 0.85).abs() < 1e-3
            && (a.display.window.center() - w0.center()).abs() < 1e-3
    );
    press(&mut a, "W");
    assert!((a.display.window.width() - w0.width()).abs() < 1e-2);
    press(&mut a, "b");
    assert!(a.display.window.center() < w0.center(), "brighter = lower centre");
    press(&mut a, "B B");
    assert!(a.display.window.center() > w0.center());
    for _ in 0..200 {
        press(&mut a, "w");
    }
    assert!(a.display.window.width() > 0.0, "width never collapses");
    press(&mut a, "r");
    assert_eq!(a.display.window, w0);

    assert_eq!(a.display.cmap, Colormap::Gray);
    press(&mut a, "c c");
    assert_eq!(a.display.cmap, Colormap::Inferno);
    press(&mut a, "C");
    assert_eq!(a.display.cmap, Colormap::Hot);
    assert!(draw_once(&a, 100, 30).lines().next().unwrap().contains("hot "));

    // radiological: axial shows R on the left; header says so
    let neuro = draw_once(&a, 100, 30);
    press(&mut a, "R");
    let radio = draw_once(&a, 100, 30);
    // the axial pane's left-edge label (first column inside its border)
    let left_label = |t: &str| t.lines().find_map(|l| ["┃L", "┃R"].into_iter().find(|p| l.starts_with(p))).unwrap();
    assert_eq!(left_label(&neuro), "┃L");
    assert_eq!(left_label(&radio), "┃R");
    assert!(radio.lines().next().unwrap().contains("radiological"));
}

fn mouse(a: &mut App, kind: voxbox_core::input::MouseEventKind, col: u16, row: u16) {
    a.handle_mouse(voxbox_core::input::MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE });
}

#[test]
fn mouse_click_wheel_and_window_drag() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    for graphics in [false, true] {
        let mut a = app(1);
        if graphics {
            with_iterm2(&mut a);
        }
        draw_once(&a, 120, 40);
        let (coronal_rect, g) = {
            let h = a.pointer.hits.borrow();
            let (_, r, g) = h.panes.iter().find(|(p, _, _)| *p == Plane::Coronal).copied().unwrap();
            (r, g.unwrap())
        };
        // click the top-left corner of the coronal image: canonical i = 0 (subject left), k = top
        // (the cell containing the image's top-left corner)
        let (c, r) = (g.x0.floor() as u16, g.y0.floor() as u16);
        mouse(&mut a, K::Down(MouseButton::Left), c, r);
        assert_eq!(a.nav.active, Plane::Coronal, "graphics={graphics}");
        assert_eq!(a.nav.cursor[0], 0, "graphics={graphics} {g:?}");
        assert_eq!(a.nav.cursor[2], 25, "graphics={graphics} {g:?}");
        let j = a.nav.cursor[1];
        assert_eq!(j, 14, "the coronal slice itself is unchanged");
        // drag to the bottom-right corner (clamped to the image)
        mouse(&mut a, K::Drag(MouseButton::Left), coronal_rect.right() - 1, coronal_rect.bottom() - 1);
        assert_eq!((a.nav.cursor[0], a.nav.cursor[2]), (23, 0), "graphics={graphics}");
        mouse(&mut a, K::Up(MouseButton::Left), 0, 0);
        // wheel over the axial pane steps axial slices and focuses it
        draw_once(&a, 120, 40);
        let axial = a.pointer.hits.borrow().panes.iter().find(|(p, _, _)| *p == Plane::Axial).unwrap().1;
        mouse(&mut a, K::ScrollUp, axial.x + 3, axial.y + 3);
        assert_eq!((a.nav.active, a.nav.cursor[2]), (Plane::Axial, 1));
        // right-drag: right = wider window, down = darker (higher centre)
        let w0 = a.display.window;
        mouse(&mut a, K::Down(MouseButton::Right), axial.x + 5, axial.y + 5);
        mouse(&mut a, K::Drag(MouseButton::Right), axial.x + 15, axial.y + 10);
        assert!(a.display.window.width() > w0.width() && a.display.window.center() > w0.center());
        mouse(&mut a, K::Up(MouseButton::Right), 0, 0);
        // panel: click focuses, wheel scrolls
        press(&mut a, "i Tab");
        assert!(!a.panels.meta_focus);
        draw_once(&a, 160, 30);
        let panel = a.pointer.hits.borrow().panel.unwrap();
        mouse(&mut a, K::Down(MouseButton::Left), panel.x + 2, panel.y + 2);
        assert!(a.panels.meta_focus);
        mouse(&mut a, K::ScrollDown, panel.x + 2, panel.y + 2);
        assert_eq!(a.panels.meta_scroll[0], 3);
    }
}

#[test]
fn snapshot_header_panel() {
    let mut a = app(1);
    press(&mut a, "i");
    insta::assert_snapshot!(frame(&a, 140, 40));
}

// ---- zoom view ----

/// Draw once at 140×40 so the zoom view's geometry (used for clamping and the mouse) is known.
fn drawn(a: &App) {
    draw_once(a, 140, 40);
}

fn main_view(a: &App) -> voxbox_core::app::ViewHit {
    a.pointer.hits.borrow().zoom_main.expect("zoom view drawn")
}

#[test]
fn zoom_keys_limits_and_per_plane_memory() {
    let mut a = app(1);
    press(&mut a, "z");
    assert_eq!(a.layout.zoom, Some(Plane::Axial));
    drawn(&a);
    assert_eq!(a.layout.zooms[0].factor, 1.0);
    press(&mut a, "+ +");
    assert!((a.layout.zooms[0].factor - 1.5625).abs() < 1e-9);
    drawn(&a);
    let r = main_view(&a).region;
    // ×1.5625 shows 1/1.5625 of the ×1 extent
    press(&mut a, "0");
    drawn(&a);
    let r1 = main_view(&a).region;
    assert!((r1.width() / r.width() - 1.5625).abs() < 1e-6);
    // zoom limits: never below ×1, never past max_zoom (≥ 4 voxels across)
    press(&mut a, "- - -");
    assert_eq!(a.layout.zooms[0].factor, 1.0);
    for _ in 0..60 {
        press(&mut a, "+");
        drawn(&a);
    }
    let v = main_view(&a);
    assert!((a.layout.zooms[0].factor - v.frame.max_zoom()).abs() < 1e-9);
    assert!(v.region.width().min(v.region.height()) >= 4.0 - 1e-9);
    // another plane keeps its own zoom; coming back restores the axial one
    let z_ax = a.layout.zooms[0];
    press(&mut a, "2");
    assert_eq!(a.layout.zoom, Some(Plane::Coronal));
    assert_eq!(a.layout.zooms[1].factor, 1.0);
    press(&mut a, "1");
    assert_eq!(a.layout.zooms[0], z_ax);
    // slices step without moving the view; Esc leaves zoom view (the panel closes first)
    let before = main_view(&a).region;
    press(&mut a, "Up Up");
    drawn(&a);
    assert_eq!(main_view(&a).region, before);
    press(&mut a, "i Esc");
    assert!(a.panels.meta.is_none() && a.layout.zoom.is_some());
    press(&mut a, "Esc");
    assert!(a.layout.zoom.is_none() && !a.req.quit);
    // + from the normal view opens zoom view, zoomed in on the cursor
    press(&mut a, "0");
    press(&mut a, "3 +");
    assert_eq!(a.layout.zoom, Some(Plane::Sagittal));
    assert!(a.layout.zooms[2].factor > 1.0);
    // # toggles the crosshair now
    press(&mut a, "#");
    assert!(!a.display.crosshair);
}

#[test]
fn keyboard_zoom_keeps_the_crosshair_in_place_and_pans_clamp() {
    let mut a = app(1);
    a.nav.cursor = [8, 18, 13]; // off-centre in the axial plane
    // zoom in until the view is smaller than the slice on both axes (else an axis stays centred by design)
    press(&mut a, "z");
    drawn(&a);
    for _ in 0..6 {
        press(&mut a, "+");
        drawn(&a);
    }
    let v = main_view(&a);
    assert!(v.region.x0 >= 0.0 && v.region.x1 <= v.frame.w as f64, "{:?}", v.region);
    let cur = |a: &App| {
        let (x, y) = Plane::Axial.cursor_xy(a.vol.as_ref().unwrap().canon.dims, a.nav.cursor, a.display.radiological);
        (x as f64 + 0.5, y as f64 + 0.5)
    };
    let on_screen = |v: voxbox_core::app::ViewHit, p: (f64, f64)| v.region.pixel_of(v.frame.cw, v.frame.ch, p.0, p.1);
    let before = on_screen(v, cur(&a));
    press(&mut a, "+");
    drawn(&a);
    let after = on_screen(main_view(&a), cur(&a));
    assert!((before.0 - after.0).abs() < 1.0 && (before.1 - after.1).abs() < 1.0, "{before:?} {after:?}");

    // f centres on the cursor (as far as clamping allows); Shift+arrows pan by 10% and stop at the slice edge
    press(&mut a, "+ + + f");
    drawn(&a);
    let r = main_view(&a).region;
    assert!(r.x0 <= cur(&a).0 && cur(&a).0 <= r.x1);
    for _ in 0..40 {
        a.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        a.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    }
    drawn(&a);
    let r = main_view(&a).region;
    assert!(r.x0.abs() < 1e-9 && r.y0.abs() < 1e-9, "clamped at the top-left: {r:?}");
    let k = a.nav.cursor;
    a.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert_eq!(a.nav.cursor, k, "panning never moves the cursor");
    drawn(&a);
    assert!(main_view(&a).region.x0 > 0.0);
}

#[test]
fn zoom_mouse_wheel_drag_click_and_overview() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    for graphics in [false, true] {
        let mut a = app(1);
        if graphics {
            with_iterm2(&mut a);
        }
        // zoom in first so the view fills on both axes (else an axis stays centred by design)
        press(&mut a, "z");
        drawn(&a);
        for _ in 0..6 {
            press(&mut a, "+");
            drawn(&a);
        }
        let v = main_view(&a);
        // wheel zooms around the pointer: the slice point under it stays put
        let (c, r) = (v.pane.x + v.pane.width / 3, v.pane.y + v.pane.height / 3);
        let under = v.geom.point(c, r);
        mouse(&mut a, K::ScrollUp, c, r);
        mouse(&mut a, K::ScrollUp, c, r);
        drawn(&a);
        let v2 = main_view(&a);
        assert!(a.layout.zooms[0].factor > 5.0, "graphics={graphics}");
        let now = v2.geom.point(c, r);
        let tol = v2.geom.voxels_per_cell();
        assert!(
            (now.0 - under.0).abs() <= tol.0 && (now.1 - under.1).abs() <= tol.1,
            "graphics={graphics} {under:?} {now:?}"
        );

        // drag pans: content follows the pointer by the dragged distance; the cursor does not move
        let k = a.nav.cursor;
        let mid = (v2.pane.x + v2.pane.width / 2, v2.pane.y + v2.pane.height / 2);
        let before = v2.region;
        mouse(&mut a, K::Down(MouseButton::Left), mid.0, mid.1);
        mouse(&mut a, K::Drag(MouseButton::Left), mid.0 + 4, mid.1 + 2);
        mouse(&mut a, K::Up(MouseButton::Left), mid.0 + 4, mid.1 + 2);
        drawn(&a);
        let after = main_view(&a).region;
        let (kx, ky) = v2.geom.voxels_per_cell();
        assert!((before.x0 - after.x0 - 4.0 * kx).abs() < 1e-6, "graphics={graphics} {before:?} {after:?}");
        assert!((before.y0 - after.y0 - 2.0 * ky).abs() < 1e-6, "graphics={graphics}");
        assert_eq!(a.nav.cursor, k, "a drag is not a click");

        // a click without movement moves the cursor to the voxel under it
        let v3 = main_view(&a);
        let target = (v3.pane.x + 6, v3.pane.y + 5);
        let (vx, vy) = v3.geom.voxel(target.0, target.1);
        mouse(&mut a, K::Down(MouseButton::Left), target.0, target.1);
        mouse(&mut a, K::Up(MouseButton::Left), target.0, target.1);
        let dims = a.vol.as_ref().unwrap().canon.dims;
        assert_eq!(Plane::Axial.cursor_xy(dims, a.nav.cursor, false), (vx, vy), "graphics={graphics}");

        // overview: click centres the box there; the wheel steps slices
        let t = a.pointer.hits.borrow().zoom_thumb.expect("thumbnail");
        let spot = (t.pane.x + t.pane.width / 2 + 2, t.pane.y + t.pane.height / 2 + 1);
        mouse(&mut a, K::Down(MouseButton::Left), spot.0, spot.1);
        mouse(&mut a, K::Up(MouseButton::Left), spot.0, spot.1);
        drawn(&a);
        let want = t.geom.point(spot.0, spot.1);
        let v4 = main_view(&a);
        let want = v4.frame.clamp_center(a.layout.zooms[0].factor, want);
        let got = v4.region.center();
        assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6, "graphics={graphics} {got:?} {want:?}");
        let k = a.nav.cursor[2];
        mouse(&mut a, K::ScrollUp, spot.0, spot.1);
        assert_eq!(a.nav.cursor[2], k + 1, "wheel over the overview steps slices");
    }
}

#[test]
fn zoom_view_graphics_pans_in_place() {
    let mut a = app(1);
    with_iterm2(&mut a);
    press(&mut a, "z + +");
    let mut term = Terminal::new(TestBackend::new(140, 40)).unwrap();
    let mut draw = |a: &App| image_cells(term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap().buffer);
    let erases = |cells: &[String]| cells.iter().filter(|s| s.starts_with("\x1b[")).count();
    let first = draw(&a);
    assert_eq!((first.len(), erases(&first)), (2, 2));
    // panning and stepping re-encode in place: no erase, no flash
    for k in ["Up", "-", "f"] {
        press(&mut a, k);
        let cells = draw(&a);
        assert_eq!((cells.len(), erases(&cells)), (2, 0), "after {k}");
    }
    a.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    let cells = draw(&a);
    assert_eq!(erases(&cells), 0);
}

#[test]
fn snapshot_zoom_view_x4() {
    let mut a = app(1);
    press(&mut a, "2 z");
    drawn(&a);
    for _ in 0..6 {
        press(&mut a, "+");
        drawn(&a);
    }
    insta::assert_snapshot!(frame(&a, 120, 36));
}

// ---- full redraws never query the terminal ----

/// A TestBackend that fails the test if anything asks the terminal for the cursor position. In the real app that
/// reply races with the input thread and the query can time out ("The cursor position could not be read within a
/// normal duration"), which ended voxbox.
struct NoCursorQuery(TestBackend);

impl ratatui::backend::Backend for NoCursorQuery {
    type Error = <TestBackend as ratatui::backend::Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        self.0.draw(content)
    }
    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.hide_cursor()
    }
    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.show_cursor()
    }
    fn get_cursor_position(&mut self) -> Result<ratatui::layout::Position, Self::Error> {
        panic!("the terminal was asked for the cursor position");
    }
    fn set_cursor_position<P: Into<ratatui::layout::Position>>(&mut self, p: P) -> Result<(), Self::Error> {
        self.0.set_cursor_position(p)
    }
    fn clear(&mut self) -> Result<(), Self::Error> {
        self.0.clear()
    }
    fn clear_region(&mut self, t: ratatui::backend::ClearType) -> Result<(), Self::Error> {
        self.0.clear_region(t)
    }
    fn size(&self) -> Result<ratatui::layout::Size, Self::Error> {
        self.0.size()
    }
    fn window_size(&mut self) -> Result<ratatui::backend::WindowSize, Self::Error> {
        self.0.window_size()
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}

#[test]
fn full_redraws_do_not_query_the_cursor() {
    let mut a = app(1);
    with_iterm2(&mut a);
    let mut term = Terminal::new(NoCursorQuery(TestBackend::new(120, 40))).unwrap();
    let screen_images = |t: &Terminal<NoCursorQuery>| {
        let b = t.backend().0.buffer();
        (0..b.area.height)
            .flat_map(|y| (0..b.area.width).map(move |x| (x, y)))
            .filter(|&(x, y)| b[(x, y)].symbol().contains("]1337;File="))
            .count()
    };
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    assert_eq!(screen_images(&term), 3);
    // g: switch to half blocks -> full redraw; the screen no longer holds any image
    press(&mut a, "g");
    assert!(a.req.clear);
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    assert!(!a.req.clear);
    assert_eq!(screen_images(&term), 0, "the forced redraw cleared the old images");
    // and back, help over images, zoom view: all redraw without asking the terminal anything
    for keys in ["g", "?", "Esc", "z", "? x", "g", "g"] {
        press(&mut a, keys);
        voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    }
    assert_eq!(screen_images(&term), 2, "zoom view: big view + overview");
    // the guard works: ratatui's own Terminal::clear (what voxbox used before) does query the cursor
    let old_way = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| term.clear()));
    assert!(old_way.is_err(), "Terminal::clear no longer queries the cursor; the workaround may be unnecessary");
}

#[test]
fn resizes_settle_before_one_full_redraw() {
    use std::time::{Duration, Instant};
    use voxbox_core::app::{RESIZE_QUIET, Settle};
    let t0 = Instant::now();
    let mut s = Settle::default();
    assert!(!s.pending() && s.wait(t0).is_none() && !s.settled(t0));
    // a burst of resizes keeps pushing the redraw back
    s.resized(t0);
    s.resized(t0 + Duration::from_millis(100));
    assert!(s.pending());
    assert!(!s.settled(t0 + Duration::from_millis(200)), "only 100 ms since the last resize");
    assert_eq!(s.wait(t0 + Duration::from_millis(200)), Some(RESIZE_QUIET - Duration::from_millis(100)));
    // quiet long enough: settled exactly once
    let later = t0 + Duration::from_millis(100) + RESIZE_QUIET;
    assert!(s.settled(later));
    assert!(!s.pending() && !s.settled(later));
}

#[test]
fn a_full_redraw_repairs_a_screen_damaged_behind_ratatuis_back() {
    let mut a = app(1);
    with_iterm2(&mut a);
    press(&mut a, "z");
    let mut term = Terminal::new(NoCursorQuery(TestBackend::new(120, 40))).unwrap();
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    let good = term.backend().0.buffer().clone();
    // the terminal loses what was drawn (as when an image overruns the bottom mid-resize and the screen scrolls)
    ratatui::backend::Backend::clear_region(&mut term.backend_mut().0, ratatui::backend::ClearType::All).unwrap();
    // an ordinary frame doesn't notice: ratatui only writes cells it thinks changed
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    assert_ne!(term.backend().0.buffer(), &good);
    // Ctrl-L (and the settled redraw after a resize) repaints everything
    a.handle_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
    assert!(a.req.clear);
    assert_eq!(a.nav.t, 0, "Ctrl-L is not 'next volume'");
    voxbox_core::ui::frame(&mut term, &mut a).unwrap();
    assert_eq!(term.backend().0.buffer(), &good);
}

#[test]
fn iterm2_images_are_sized_in_cells_not_pixels() {
    // pixel sizes go stale when the font size changes; cell sizes always fill exactly the laid-out rectangle
    let mut a = app(1);
    with_iterm2(&mut a);
    for keys in ["", "z + +"] {
        press(&mut a, keys);
        let mut term = Terminal::new(TestBackend::new(140, 40)).unwrap();
        let done = term.draw(|f| voxbox_core::ui::draw(f, &a)).unwrap();
        let buf = done.buffer;
        let mut n = 0;
        for y in 0..40u16 {
            for x in 0..140u16 {
                let s = buf[(x, y)].symbol();
                let Some(i) = s.find("]1337;File=") else { continue };
                n += 1;
                let header = &s[i..s[i..].find(':').unwrap() + i];
                assert!(!header.contains("px"), "{header}");
                assert!(header.contains("preserveAspectRatio=0"), "{header}");
                // width/height = the run of skipped cells the image covers, starting at this cell
                let w: u16 = header.split("width=").nth(1).unwrap().split(';').next().unwrap().parse().unwrap();
                let h: u16 = header.split("height=").nth(1).unwrap().split(';').next().unwrap().parse().unwrap();
                assert!(x + w <= 140 && y + h <= 40, "{header} at ({x}, {y}) fits the screen");
                assert!(w > 0 && h > 0);
            }
        }
        assert_eq!(n, if keys.is_empty() { 3 } else { 2 }, "keys {keys:?}");
    }
}

#[test]
fn start_up_options_apply_when_the_volume_loads() {
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    let v = phantom(5);
    let target = [3, 20, 7];
    a.start = Startup { at: Some(At::Mm(v.canon.world(target))), vol: Some(2), window: Some((-10.0, 50.0)) };
    a.set_volume(v);
    assert_eq!(a.nav.cursor, target);
    assert_eq!(a.nav.t, 2);
    assert_eq!((a.display.window.lo, a.display.window.hi), (-10.0, 50.0));
    press(&mut a, "r");
    assert_ne!((a.display.window.lo, a.display.window.hi), (-10.0, 50.0), "r resets to the automatic range");

    // out of range: nearest voxel, last volume
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.start = Startup { at: Some(At::Mm([1e5, 1e5, 1e5])), vol: Some(99), window: None };
    let v = phantom(5);
    let far = v.canon.dims.map(|d| d - 1);
    a.set_volume(v);
    assert_eq!(a.nav.cursor, far);
    assert_eq!(a.nav.t, 4);

    // voxel (slice) indices as stored in the file: the cursor's `vox` is what was asked for
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    let v = phantom(1);
    let ijk = v.canon.voxel(target);
    a.start = Startup { at: Some(At::Vox(ijk)), ..Startup::default() };
    a.set_volume(v);
    assert_eq!(a.nav.cursor, target);
    assert_eq!(a.vol.as_ref().unwrap().canon.voxel(a.nav.cursor), ijk);

    // past the end of an axis: its last slice
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.start = Startup { at: Some(At::Vox([999, 999, 999])), ..Startup::default() };
    a.set_volume(phantom(1));
    assert_eq!(a.vol.as_ref().unwrap().canon.voxel(a.nav.cursor), [23, 27, 25], "the phantom is 24×28×26");
}

#[test]
fn the_go_to_prompt_moves_the_cursor_to_typed_voxel_indices() {
    let mut a = app(5);
    let vox = |a: &App| a.vol.as_ref().unwrap().canon.voxel(a.nav.cursor);
    type_text(&mut a, ":3 4 5");
    assert!(a.modes.goto.is_some());
    press(&mut a, "Enter");
    assert!(a.modes.goto.is_none());
    assert_eq!((vox(&a), a.nav.t), ([3, 4, 5], 0), "three numbers leave the volume alone");
    // commas work too, and a fourth number is the volume
    type_text(&mut a, ":7,8, 9,2");
    press(&mut a, "Enter");
    assert_eq!((vox(&a), a.nav.t), ([7, 8, 9], 2));
    // past the end: the last slice and volume
    type_text(&mut a, ":999 999 999 99");
    press(&mut a, "Enter");
    assert_eq!((vox(&a), a.nav.t), ([23, 27, 25], 4), "the phantom is 24×28×26×5");
}

#[test]
fn the_go_to_prompt_refuses_bad_input_and_keeps_its_keys_to_itself() {
    let mut a = app(1);
    let start = a.nav.cursor;
    // a volume index for a 3D image: nothing moves, the prompt says why
    type_text(&mut a, ":1 2 3 4");
    press(&mut a, "Enter");
    assert_eq!(a.nav.cursor, start);
    assert!(a.modes.goto.as_ref().unwrap().note.as_ref().unwrap().contains("one volume"));
    assert!(frame(&a, 120, 30).lines().last().unwrap().contains("one volume"));
    // typing clears the note; too few numbers and non-numbers are refused as well
    press(&mut a, "Backspace Backspace Backspace Backspace");
    assert!(a.modes.goto.as_ref().unwrap().note.is_none());
    press(&mut a, "Enter");
    assert!(a.modes.goto.as_ref().unwrap().note.as_ref().unwrap().contains("got 2 numbers"));
    a.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    type_text(&mut a, "1 q -3");
    press(&mut a, "Enter");
    assert!(a.modes.goto.as_ref().unwrap().note.as_ref().unwrap().contains("`q` is not a whole number"));
    // q was typed, not obeyed; Esc closes the prompt and nothing else
    assert!(!a.req.quit);
    press(&mut a, "Esc");
    assert!(a.modes.goto.is_none() && !a.req.quit);
    assert_eq!(a.nav.cursor, start);
    // an empty prompt closes on Enter, without zooming
    press(&mut a, ": Enter");
    assert!(a.modes.goto.is_none() && a.layout.zoom.is_none());
    // no volume, no prompt
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    press(&mut a, ":");
    assert!(a.modes.goto.is_none());
}

#[test]
fn snapshot_go_to_prompt() {
    let mut a = app(5);
    type_text(&mut a, ":3 4 5");
    insta::assert_snapshot!(frame(&a, 100, 30).lines().last().unwrap().to_string());
}

fn files(n: usize) -> Vec<std::path::PathBuf> {
    (0..n).map(|i| format!("sub-0{i}.nii").into()).collect()
}

/// What the main loop does: start the waiting file, if any, and mark it as loading.
fn begin(a: &mut App) -> Option<(String, u64)> {
    let (p, id) = a.begin_load()?;
    a.loading = Some(Loading { read: Arc::new(AtomicU64::new(0)), total: 1, started: std::time::Instant::now() });
    Some((p.display().to_string(), id))
}

#[test]
fn n_and_p_switch_files_one_load_at_a_time() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(files(3));
    assert_eq!(begin(&mut a), Some(("sub-00.nii".into(), 1)));
    assert_eq!(begin(&mut a), None, "nothing else waiting");
    a.on_msg(Msg::Loaded(1, phantom(1)));
    assert!(a.vol.is_some() && a.loading.is_none());

    press(&mut a, "p");
    assert_eq!(a.files.want, None, "no wrap-around before the first file");
    press(&mut a, "n");
    assert_eq!(begin(&mut a), Some(("sub-01.nii".into(), 2)));
    assert!(a.vol.is_none(), "the previous volume is freed while the next one loads");
    assert_eq!((a.files.idx, a.file.as_str()), (1, "sub-01.nii"));

    // moving on while sub-01 loads: no second load until it finishes, then its result is dropped
    press(&mut a, "n");
    assert_eq!(begin(&mut a), None);
    a.on_msg(Msg::Loaded(2, phantom(1)));
    assert!(a.vol.is_none() && a.loading.is_none());
    assert_eq!(begin(&mut a), Some(("sub-02.nii".into(), 3)));
    a.on_msg(Msg::Loaded(2, phantom(1)));
    assert!(a.vol.is_none() && a.loading.is_some(), "a stale result is ignored");
    a.on_msg(Msg::Failed(3, "broken".into()));
    assert_eq!(a.error.as_deref(), Some("broken"));
    press(&mut a, "n");
    assert_eq!(a.files.want, None, "no wrap-around after the last file");

    // n then p while loading: back to the file that is loading, so its result is kept
    press(&mut a, "p");
    assert_eq!(begin(&mut a), Some(("sub-01.nii".into(), 4)));
    press(&mut a, "p");
    press(&mut a, "n");
    assert_eq!(a.files.want, None);
    a.on_msg(Msg::Loaded(4, phantom(1)));
    assert!(a.vol.is_some());

    // a single file: n and p do nothing
    let mut b = App::new(String::new(), ColorMode::TrueColor, 2.0);
    b.set_files(files(1));
    begin(&mut b);
    b.on_msg(Msg::Loaded(1, phantom(1)));
    press(&mut b, "n");
    assert_eq!(b.files.want, None);
}

#[test]
fn switching_files_keeps_the_world_position_and_volume() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.start = Startup { at: None, vol: Some(4), window: None };
    a.set_files(files(2));
    begin(&mut a);
    a.on_msg(Msg::Loaded(1, phantom(5)));
    assert_eq!(a.nav.t, 4);
    a.nav.cursor = [5, 20, 9];
    let mm = a.vol.as_ref().unwrap().canon.world(a.nav.cursor);

    // the second file: RAS storage, different grid and spacing, 2 volumes
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([40, 30, 20, 2], DType::F32, synth::diag([40, 30, 20], [3.0, 4.0, 5.0]));
    let p = synth::write_phantom(&dir.path().join("ras.nii"), &s).unwrap();
    let v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    press(&mut a, "n");
    begin(&mut a);
    a.on_msg(Msg::Loaded(2, Box::new(v)));
    let v = a.vol.as_ref().unwrap();
    let got = v.canon.world(a.nav.cursor);
    for (g, w) in got.iter().zip(mm) {
        assert!((g - w).abs() <= 2.5, "{got:?} vs {mm:?}: within half a voxel");
    }
    assert_eq!(a.nav.t, 1, "volume kept, clamped to the last one");
}

#[test]
fn snapshot_two_files() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(files(2));
    begin(&mut a);
    a.on_msg(Msg::Loaded(1, phantom(1)));
    insta::assert_snapshot!(frame(&a, 140, 30));
}

#[test]
fn snapshot_error_with_more_files() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(files(3));
    begin(&mut a);
    a.on_msg(Msg::Failed(1, "sub-00.nii: not a NIfTI or Analyze file".into()));
    insta::assert_snapshot!(frame(&a, 100, 16));
}

fn type_text(a: &mut App, text: &str) {
    for c in text.chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
}

fn loaded_with_files(n: usize) -> App {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(files(n));
    begin(&mut a);
    a.on_msg(Msg::Loaded(1, phantom(1)));
    a
}

#[test]
fn picker_filters_and_opens_a_file() {
    let mut a = loaded_with_files(12);
    press(&mut a, "o");
    assert!(a.files.picker.is_some());
    assert_eq!(a.picker_matches().len(), 12);
    type_text(&mut a, "SUB 1");
    assert_eq!(a.picker_matches(), [1, 10, 11], "every word, ignoring case");
    press(&mut a, "Down");
    press(&mut a, "Enter");
    assert!(a.files.picker.is_none());
    assert_eq!(a.files.want, Some(10));

    // keys type into the query instead of acting: q doesn't quit
    let mut a = loaded_with_files(3);
    press(&mut a, "o");
    type_text(&mut a, "qn");
    assert!(!a.req.quit && a.files.want.is_none());
    assert_eq!(a.files.picker.as_ref().unwrap().query, "qn");
    press(&mut a, "Esc");
    assert!(a.files.picker.is_none() && !a.req.quit);
    // choosing the file already shown changes nothing
    press(&mut a, "o");
    press(&mut a, "Enter");
    assert_eq!(a.files.want, None);
}

#[test]
fn picker_expands_globs_and_paths_into_a_new_list() {
    let mut a = loaded_with_files(3);
    press(&mut a, "o");
    type_text(&mut a, "data/*.nii");
    press(&mut a, "Enter");
    assert_eq!(a.req.expand.as_deref(), Some("data/*.nii"), "a glob is expanded");
    a.req.expand = None;

    // no file matches the query: it is tried as a path
    a.files.picker.as_mut().unwrap().query = "../other".into();
    press(&mut a, "Enter");
    assert_eq!(a.req.expand.as_deref(), Some("../other"));
    a.on_expanded(Err("../other: no such file".into()));
    assert_eq!(a.files.picker.as_ref().unwrap().note, Some(("../other: no such file".into(), true)));

    // the new list keeps the shown file if it is in it…
    let mut list = vec!["x/a.nii".into(), "sub-00.nii".into(), "x/b.nii".into()];
    a.on_expanded(Ok(list.clone()));
    assert_eq!((a.files.list.len(), a.files.idx, a.files.want), (3, 1, None));
    let p = a.files.picker.as_ref().unwrap();
    assert_eq!((p.query.as_str(), p.sel, p.note.clone()), ("", 1, Some(("3 files".into(), false))));
    // …otherwise the first file opens
    list.remove(1);
    a.on_expanded(Ok(list));
    assert_eq!((a.files.idx, a.files.want), (0, Some(0)));
    assert_eq!(begin(&mut a).map(|(p, _)| p), Some("x/a.nii".into()));
}

#[test]
fn snapshot_picker() {
    let mut a = loaded_with_files(12);
    press(&mut a, "o");
    type_text(&mut a, "sub-01");
    press(&mut a, "Down");
    insta::assert_snapshot!(frame(&a, 100, 24));
}

/// The plot's title (the footer's "t time series" hint doesn't match).
const PLOT: &str = "time series · vox";

/// A 4D phantom with the cursor in the blob at the back, which pulses with t.
fn app_4d_blob() -> App {
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.start = Startup { at: Some(At::Mm([0.0, -62.0, 8.0])), ..Startup::default() };
    a.set_volume(phantom(8));
    a
}

#[test]
fn snapshot_timeseries_4d() {
    insta::assert_snapshot!(frame(&app_4d_blob(), 140, 40));
}

#[test]
fn timeseries_shown_for_4d_and_toggles() {
    let mut a = app_4d_blob();
    let f = frame(&a, 140, 40);
    assert!(f.contains(PLOT) && f.contains("tSNR"), "{f}");
    press(&mut a, "t");
    let f = frame(&a, 140, 40);
    assert!(!f.contains(PLOT), "{f}");
    assert!(a.pointer.hits.borrow().ts.is_none());
    press(&mut a, "t");
    assert!(frame(&a, 140, 40).contains(PLOT));
}

#[test]
fn timeseries_not_for_3d_or_short_terminals() {
    let mut a = app(1);
    assert!(!frame(&a, 140, 40).contains(PLOT));
    press(&mut a, "t");
    assert!(a.panels.show_ts, "t does nothing for a 3D file");
    let a = app_4d_blob();
    assert!(!frame(&a, 100, 16).contains(PLOT), "too short: the panes keep the room");
}

#[test]
fn timeseries_click_drag_and_wheel_set_the_volume() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    for graphics in [false, true] {
        let mut a = app_4d_blob();
        if graphics {
            with_iterm2(&mut a);
        }
        draw_once(&a, 140, 40);
        let h = a.pointer.hits.borrow().ts.unwrap();
        let (g, row) = (h.graph, h.graph.y + 1);
        mouse(&mut a, K::Down(MouseButton::Left), g.right() - 1, row);
        assert_eq!(a.nav.t, 7, "right edge: last volume");
        mouse(&mut a, K::Drag(MouseButton::Left), g.x, row);
        assert_eq!(a.nav.t, 0, "left edge: first volume");
        // the middle of volume 3's column
        mouse(&mut a, K::Drag(MouseButton::Left), g.x + (g.width as f64 * 3.5 / 8.0) as u16, row);
        assert_eq!(a.nav.t, 3);
        // dragging past the plot keeps following, clamped
        mouse(&mut a, K::Drag(MouseButton::Left), 139, 2);
        assert_eq!(a.nav.t, 7);
        mouse(&mut a, K::Up(MouseButton::Left), 139, 2);
        mouse(&mut a, K::ScrollDown, g.x + 5, row);
        assert_eq!(a.nav.t, 6, "wheel steps the volume");
        assert_eq!(a.nav.cursor, app_4d_blob().nav.cursor, "the cursor never moved");
    }
}

/// Row `y` of a rendered frame.
fn row(f: &str, y: u16) -> &str {
    f.lines().nth(y as usize).unwrap()
}

#[test]
fn timeseries_labels_the_current_volume_at_its_marker() {
    let mut a = app_4d_blob();
    press(&mut a, "Right Right Right");
    let f = frame(&a, 140, 40);
    let h = a.pointer.hits.borrow().ts.unwrap();
    let top = row(&f, h.graph.y);
    let col = voxbox_core::ui::timeseries::marker_col(h.graph, 3, 8) as usize;
    // column where `s` starts in row `top`
    let at = |top: &str, s: &str| top.find(s).map(|b| top[..b].chars().count());
    let label =
        format!(" vol 3 · 6 s · {} ", voxbox_core::ui::panes::num(a.vol.as_ref().unwrap().at(a.nav.cursor, 3) as f64));
    assert_eq!(at(top, &label), Some(col + 1), "label just right of the marker: {top}");
    // at the last volume there is no room on the right: the label ends just left of the marker
    press(&mut a, "]");
    assert_eq!(a.nav.t, 7);
    let f = frame(&a, 140, 40);
    let top = row(&f, h.graph.y);
    let col = voxbox_core::ui::timeseries::marker_col(h.graph, 7, 8) as usize;
    let label =
        format!(" vol 7 · 14 s · {} ", voxbox_core::ui::panes::num(a.vol.as_ref().unwrap().at(a.nav.cursor, 7) as f64));
    let n = label.chars().count();
    assert_eq!(at(top, &label), Some(col - n), "label ends just left of the marker: {top}");
}

/// Which of the footer's (vox, mm) numbers is marked as the one slicing steps: underlined with plane colours, in the
/// accent without them.
fn footer_highlight(a: &App) -> (Option<usize>, Option<usize>) {
    let (cols, rows) = (160, 40);
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    let y = rows - 1;
    // whitespace-separated words of the footer with the style of their first cell, up to "value"
    let mut words: Vec<(String, bool)> = Vec::new();
    let mut prev_blank = true;
    for x in 0..cols {
        let c = &buf[(x, y)];
        let blank = c.symbol() == " ";
        if !blank {
            if prev_blank {
                let hi = if a.display.plane_colors {
                    c.modifier.contains(ratatui::style::Modifier::UNDERLINED)
                } else {
                    c.fg == voxbox_core::ui::theme::accent()
                };
                words.push((String::new(), hi));
            }
            words.last_mut().unwrap().0.push_str(c.symbol());
        }
        prev_blank = blank;
    }
    let at = |label: &str| {
        let i = words.iter().position(|(w, _)| w == label).unwrap();
        words[i + 1..i + 4].iter().position(|(_, hi)| *hi)
    };
    (at("vox"), at("mm"))
}

#[test]
fn footer_highlights_the_coordinate_that_slicing_steps() {
    // voxel axes 0, 1, 2 run towards S, R, A: canonical R/A/S are fed by voxel axes 1, 2, 0
    let dir = tempfile::tempdir().unwrap();
    let aff = [[0.0, 2.0, 0.0, -20.0], [0.0, 0.0, 2.0, -20.0], [2.0, 0.0, 0.0, -20.0]];
    let s = Spec::new([20, 22, 24, 1], DType::I16, aff);
    let p = synth::write_phantom(&dir.path().join("perm.nii"), &s).unwrap();
    let v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    let mut a = App::new("perm.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(v));

    press(&mut a, "1");
    assert_eq!(a.nav.active, Plane::Axial);
    assert_eq!(footer_highlight(&a), (Some(0), Some(2)));
    press(&mut a, "2");
    assert_eq!(footer_highlight(&a), (Some(2), Some(1)));
    press(&mut a, "3");
    assert_eq!(footer_highlight(&a), (Some(1), Some(0)));
    // the zoom view steps its own plane
    press(&mut a, "z");
    assert_eq!(footer_highlight(&a), (Some(1), Some(0)));
    // without plane colours, the same numbers in the accent
    press(&mut a, "z P");
    assert!(!a.display.plane_colors);
    assert_eq!(footer_highlight(&a), (Some(1), Some(0)));
    press(&mut a, "1");
    assert_eq!(footer_highlight(&a), (Some(0), Some(2)));
}

#[test]
fn footer_coordinates_take_the_colour_of_their_axis() {
    use voxbox_core::ui::theme;
    // voxel axes 0, 1, 2 run towards S, R, A: vox numbers coloured z, x, y; mm numbers always x, y, z
    let dir = tempfile::tempdir().unwrap();
    let aff = [[0.0, 2.0, 0.0, -20.0], [0.0, 0.0, 2.0, -20.0], [2.0, 0.0, 0.0, -20.0]];
    let s = Spec::new([20, 22, 24, 1], DType::I16, aff);
    let p = synth::write_phantom(&dir.path().join("perm.nii"), &s).unwrap();
    let v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    let mut a = App::new("perm.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(v));
    let spans = voxbox_core::ui::panes::cursor_spans(&a, a.vol.as_ref().unwrap());
    let fg = |label: &str| {
        let i = spans.iter().position(|s| s.content.trim() == label).unwrap();
        spans[i + 1..i + 6].iter().step_by(2).map(|s| s.style.fg).collect::<Vec<_>>()
    };
    let ax = |n| Some(theme::axis(n, ColorMode::TrueColor));
    assert_eq!(fg("vox"), [ax(2), ax(0), ax(1)]);
    assert_eq!(fg("mm"), [ax(0), ax(1), ax(2)]);
}

#[test]
fn switching_between_the_header_and_layers_tabs_redraws_the_moved_images() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = app(1);
    with_iterm2(&mut a);
    let mut term = Terminal::new(TestBackend::new(240, 60)).unwrap();
    let mut draw = |a: &App| image_cells(term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap().buffer);
    let erases = |cells: &[String]| cells.iter().filter(|s| s.starts_with("\x1b[")).count();
    press(&mut a, "i");
    draw(&a);
    // the layers column is narrower than the header's: the images move, so each is erased and sent again
    press(&mut a, "L");
    let cells = draw(&a);
    assert_eq!((cells.len(), erases(&cells)), (3, 3), "i → L by key");
    let tab = a.pointer.hits.borrow().panel_tabs.iter().find(|t| t.0 == voxbox_core::app::Meta::Header).unwrap().1;
    mouse(&mut a, K::Down(MouseButton::Left), tab.x + 1, tab.y);
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Header));
    let cells = draw(&a);
    assert_eq!((cells.len(), erases(&cells)), (3, 3), "L → i by click");
}

/// The gradients strip's title.
const STRIP: &str = "gradients ·";

/// The 4D phantom (8 volumes) with a gradient table next to it: two b0s and two shells, with directions unless
/// `bvec` is None.
fn app_dwi(bval: &str, bvec: Option<&str>) -> App {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([24, 28, 26, 8], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    let p = synth::write_phantom(&dir.path().join("phantom_dwi.nii"), &s).unwrap();
    std::fs::write(dir.path().join("phantom_dwi.bval"), bval).unwrap();
    if let Some(b) = bvec {
        std::fs::write(dir.path().join("phantom_dwi.bvec"), b).unwrap();
    }
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    v.path = "data/phantom_dwi.nii".into();
    let mut a = App::new("phantom_dwi.nii".into(), ColorMode::TrueColor, 2.0);
    a.start = Startup { at: Some(At::Mm([0.0, -62.0, 8.0])), ..Startup::default() };
    a.set_volume(Box::new(v));
    a
}

const BVAL: &str = "5 1000 1005 995 5 2000 1990 2010";
const BVEC: &str = "0 1 0 0 0 0.6 0 0.7\n0 0 1 0 0 0 0.6 0.7\n0 0 0 1 0 0.8 -0.8 0.1\n";

#[test]
fn snapshot_gradients_strip() {
    let mut a = app_dwi(BVAL, Some(BVEC));
    press(&mut a, "Right Right Right Right Right");
    insta::assert_snapshot!(frame(&a, 140, 44));
}

#[test]
fn gradients_strip_sits_under_the_plot_on_the_same_columns() {
    let a = app_dwi(BVAL, Some(BVEC));
    let f = frame(&a, 140, 44);
    assert!(f.contains(PLOT), "{f}");
    assert!(f.contains("gradients · 3 shells · b0×2 · 1000×3 · 2000×3"), "{f}");
    assert!(f.contains(".bval + .bvec"), "{f}");
    // the key is on the bottom edge: directions are on the images, not in the strip
    assert!(f.contains("· bars b-value · direction g ╱ on each image's edge "), "{f}");
    assert!(!f.contains("L–R"), "no direction colours: {f}");
    let (ts, g) = (a.pointer.hits.borrow().ts.unwrap(), a.pointer.hits.borrow().grad.unwrap());
    assert_eq!(g.panel.y, ts.panel.bottom(), "directly under the plot");
    assert_eq!((g.graph.x, g.graph.width, g.nt), (ts.graph.x, ts.graph.width, ts.nt), "the plot's columns");
    assert_eq!(g.graph.height, 2, "two rows of bars");
    // bars: a sliver for b0, half height for b = 1000, full for the largest
    let cell = |t: usize, dy: u16| {
        let col = voxbox_core::ui::timeseries::marker_col(g.graph, t, 8);
        row(&f, g.graph.y + dy).chars().nth(col as usize).unwrap()
    };
    assert_eq!((cell(4, 0), cell(4, 1)), (' ', '▁'), "b0: a sliver");
    assert_eq!((cell(1, 0), cell(1, 1)), (' ', '█'), "b = 1000 of 2010");
    assert_eq!((cell(7, 0), cell(7, 1)), ('█', '█'), "the largest b-value fills the bar");
    assert!(!frame(&a, 70, 44).contains("on each image's edge"), "left out when it doesn't fit");
}

#[test]
fn gradients_strip_colours_shells() {
    use ratatui::style::Color;
    let a = app_dwi(BVAL, Some(BVEC));
    let mut term = Terminal::new(TestBackend::new(140, 44)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, &a)).unwrap();
    let g = a.pointer.hits.borrow().grad.unwrap();
    let buf = term.backend().buffer();
    let fg = |t: usize, dy: u16| buf[(voxbox_core::ui::timeseries::marker_col(g.graph, t, 8), g.graph.y + dy)].fg;
    // volumes of one shell share a colour, shells differ, b0 is dim
    assert_eq!(fg(1, 1), fg(3, 1));
    assert_eq!(fg(5, 1), fg(7, 1));
    assert_ne!(fg(1, 1), fg(5, 1));
    assert_eq!(fg(4, 1), voxbox_core::ui::theme::dim_fg());
    // the current volume (0, a b0) keeps its shell's colour across its whole bar: colour only ever means shell
    let cols = |t: usize| (g.graph.x..g.graph.right()).filter(move |&c| g.volume_at(c) == t);
    assert!(cols(0).count() > 1, "several columns per volume at this width");
    for c in cols(0) {
        let cell = &buf[(c, g.graph.y + 1)];
        assert_eq!((cell.fg, cell.bg), (voxbox_core::ui::theme::dim_fg(), Color::Reset), "column {c}");
    }
    // ... and is marked by a tick on the bottom border under the whole bar, and only there
    let tick = g.graph.bottom();
    let ticked = |c: u16| {
        let cell = &buf[(c, tick)];
        cell.fg == voxbox_core::ui::theme::CURRENT || cell.bg == voxbox_core::ui::theme::CURRENT
    };
    assert!(cols(0).all(ticked), "under the whole bar");
    assert!(!cols(1).any(ticked), "not under the next volume");
}

#[test]
fn gradients_tie_the_current_volume_to_its_legend_entry() {
    use ratatui::style::Color;
    let mut a = app_dwi(BVAL, Some(BVEC));
    press(&mut a, "Right"); // volume 1: b = 1000
    let mut term = Terminal::new(TestBackend::new(140, 44)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, &a)).unwrap();
    let g = a.pointer.hits.borrow().grad.unwrap();
    let buf = term.backend().buffer();
    let shell = buf[(voxbox_core::ui::timeseries::marker_col(g.graph, 1, 8), g.graph.y + 1)].fg;
    assert_ne!(shell, Color::Reset);
    // the cells of a row whose text is `s`, found on that row
    let find = |y: u16, s: &str| {
        let line: String = (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect();
        let i = line.find(s).unwrap_or_else(|| panic!("{s:?} not on row {y}: {line}"));
        let x = line[..i].chars().count() as u16;
        (x..x + s.chars().count() as u16).map(|x| buf[(x, y)].clone()).collect::<Vec<_>>()
    };
    // the legend entry of its shell is filled with the shell's colour; the others are not
    let top = g.panel.y;
    assert!(find(top, "1000×3").iter().all(|c| c.bg == shell), "current shell filled");
    assert!(find(top, "2000×3").iter().all(|c| c.bg == Color::Reset), "other shells not");
    // its b-value is written in that colour on the strip's edge and on the plot's marker label
    let b = format!("b={}", voxbox_core::ui::panes::num(1000.0));
    assert!(find(g.panel.bottom() - 1, &b).iter().all(|c| c.fg == shell), "strip label");
    assert!(find(a.pointer.hits.borrow().ts.unwrap().graph.y, &b).iter().all(|c| c.fg == shell), "plot label");
}

#[test]
fn gradients_label_the_current_volume() {
    let mut a = app_dwi(BVAL, Some(BVEC));
    let f = frame(&a, 140, 44);
    let h = a.pointer.hits.borrow().ts.unwrap();
    assert!(row(&f, h.graph.y).contains("· b=5 "), "b0: the b-value alone: {}", row(&f, h.graph.y));
    assert!(!row(&f, h.graph.y).contains("g=("));
    press(&mut a, "] Left Left");
    assert_eq!(a.nav.t, 5);
    let f = frame(&a, 140, 44);
    assert!(row(&f, h.graph.y).contains("· b=2000 g=(0.60 0.00 0.80) "), "{}", row(&f, h.graph.y));
    let g = a.pointer.hits.borrow().grad.unwrap();
    assert!(
        row(&f, g.panel.bottom() - 1).contains(" vol 5 · b=2000 g=(0.60 0.00 0.80) "),
        "on the strip's bottom edge"
    );
}

#[test]
fn gradients_strip_hides_with_the_plot_and_drops_first_when_short() {
    let mut a = app_dwi(BVAL, Some(BVEC));
    // 22 rows of image area: room for the plot, not for the strip
    let f = frame(&a, 140, 24);
    assert!(f.contains(PLOT) && !f.contains(STRIP), "{f}");
    assert!(a.pointer.hits.borrow().grad.is_none());
    assert!(row(&f, a.pointer.hits.borrow().ts.unwrap().graph.y).contains("· b=5 "), "the label still has the b-value");
    assert!(frame(&a, 140, 44).contains(STRIP));
    press(&mut a, "t");
    let f = frame(&a, 140, 44);
    assert!(!f.contains(PLOT) && !f.contains(STRIP), "{f}");
    assert!(a.pointer.hits.borrow().grad.is_none());
    // images without a table have no strip
    let b = app_4d_blob();
    assert!(!frame(&b, 140, 44).contains(STRIP));
    assert!(b.pointer.hits.borrow().grad.is_none());
}

#[test]
fn gradients_strip_click_drag_and_wheel_set_the_volume() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = app_dwi(BVAL, Some(BVEC));
    draw_once(&a, 140, 44);
    let g = a.pointer.hits.borrow().grad.unwrap().graph;
    mouse(&mut a, K::Down(MouseButton::Left), g.right() - 1, g.y + 1);
    assert_eq!(a.nav.t, 7);
    mouse(&mut a, K::Drag(MouseButton::Left), g.x + (g.width as f64 * 2.5 / 8.0) as u16, g.y + 2);
    assert_eq!(a.nav.t, 2);
    mouse(&mut a, K::Up(MouseButton::Left), g.x, g.y);
    mouse(&mut a, K::ScrollUp, g.x + 3, g.y);
    assert_eq!(a.nav.t, 3, "wheel steps the volume");
    assert_eq!(a.nav.cursor, app_dwi(BVAL, Some(BVEC)).nav.cursor, "the cursor never moved");
}

#[test]
fn gradients_without_directions_or_with_a_bad_table() {
    let a = app_dwi(BVAL, None);
    let f = frame(&a, 140, 44);
    let g = a.pointer.hits.borrow().grad.unwrap();
    assert_eq!(g.graph.height, 2, "bars only");
    assert!(f.contains("gradients · 3 shells") && f.contains(" .bval ") && !f.contains(".bvec"), "{f}");
    assert!(f.contains("· bars b-value") && !f.contains("· direction"), "{f}");
    // a table of the wrong length is not drawn: the strip says why
    let a = app_dwi("0 1000 2000", Some(BVEC));
    let f = frame(&a, 140, 44);
    let g = a.pointer.hits.borrow().grad.unwrap();
    assert!(f.contains("gradients · directions only"), "{f}");
    assert!(f.contains("phantom_dwi.bval: 3 b-values for 8 volumes"), "{f}");
    assert!(f.contains("no b-values; directions are on each image's edge"), "{f}");
    assert_eq!(g.graph.height, 1);
    let a = app_dwi("0 1000 2000", None);
    let f = frame(&a, 140, 44);
    assert!(f.contains("gradient table not usable") && f.contains("3 b-values for 8 volumes"), "{f}");
    assert!(f.contains(PLOT));
}

#[test]
fn gradients_shorten_the_marker_label_on_narrow_plots() {
    // in the middle of a narrow plot the full label fits neither side of the marker: the direction goes first
    let mut a = app_dwi(BVAL, Some(BVEC));
    press(&mut a, "Right Right Right");
    let top = |a: &App, cols: u16| {
        let f = frame(a, cols, 44);
        let y = a.pointer.hits.borrow().ts.unwrap().graph.y;
        row(&f, y).to_string()
    };
    let wide = top(&a, 140);
    assert!(wide.contains(" · b=995 g=(0.00 0.00 1.00) "), "{wide}");
    let narrow = top(&a, 80);
    assert!(narrow.contains(" vol 3 · 6 s · ") && narrow.contains(" · b=995 ") && !narrow.contains("g=("), "{narrow}");
    // beside the header panel the plot only has the left column
    press(&mut a, "i");
    let beside = top(&a, 100);
    assert!(beside.contains(" vol 3 · 6 s · "), "{beside}");
    // with no room for the b-value either, the plain label stays
    press(&mut a, "i");
    let tiny = top(&a, 44);
    assert!(tiny.contains(" vol 3 · 6 s · ") && !tiny.contains("b="), "{tiny}");
}

#[test]
fn gradient_compass_on_the_pane_edges() {
    let mut a = app_dwi(BVAL, Some(BVEC));
    let bottoms = |a: &App, cols: u16, rows: u16| {
        let f = frame(a, cols, rows);
        let hits = a.pointer.hits.borrow().panes.clone();
        hits.iter().map(|(_, r, _)| row(&f, r.bottom() - 1).to_string()).collect::<Vec<_>>()
    };
    assert!(bottoms(&a, 140, 44).iter().all(|b| !b.contains(" g ")), "b0: no compass");
    press(&mut a, "Right Right Right Right Right");
    // file g = (0.6, 0, 0.8) in an LAS image: world (−0.6, 0, 0.8), an axis from left-superior to right-inferior
    let b = bottoms(&a, 140, 44);
    assert!(b[0].contains(" g ─ 60% ━┛"), "axial: {}", b[0]);
    assert!(b[0].contains(" g ╲ 100% ─╯"), "coronal: {}", b[0]);
    assert!(b[0].contains(" g │ 80% ─╯"), "sagittal: {}", b[0]);
    press(&mut a, "R");
    let b = bottoms(&a, 140, 44);
    assert!(b[0].contains(" g ╱ 100% ─╯") && b[0].contains(" g │ 80% ─╯"), "radiological: {}", b[0]);
    press(&mut a, "R");
    // the zoom view: on the main view, not on the overview thumbnail
    press(&mut a, "z");
    let f = frame(&a, 140, 44);
    let main = a.pointer.hits.borrow().zoom_main.unwrap().pane;
    let thumb = a.pointer.hits.borrow().zoom_thumb.unwrap().pane;
    assert!(row(&f, main.bottom() - 1).contains(" g ─ 60% "), "{f}");
    let thumb_edge: String = row(&f, thumb.bottom() - 1).chars().skip(thumb.x as usize).collect();
    assert!(!thumb_edge.contains(" g "), "{thumb_edge}");
}

#[test]
fn gradient_compass_colours_and_graphics_mode() {
    use ratatui::style::Color;
    let mut a = app_dwi(BVAL, Some(BVEC));
    press(&mut a, "Right Right Right");
    // vol 3: superior, a vertical line on the coronal and sagittal views, in the orientation letters' colour
    let mut term = Terminal::new(TestBackend::new(140, 44)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, &a)).unwrap();
    let buf = term.backend().buffer().clone();
    let (_, coronal, _) = a.pointer.hits.borrow().panes.iter().find(|h| h.0 == Plane::Coronal).copied().unwrap();
    let y = coronal.bottom() - 1;
    let x = (coronal.x..coronal.right()).find(|&x| buf[(x, y)].symbol() == "│").unwrap();
    // with plane colours (the default): the colour of the axis it runs along, up–down (z)
    assert_eq!(buf[(x, y)].fg, voxbox_core::ui::theme::axis(2, ColorMode::TrueColor));
    assert_eq!(buf[(x + 2, y)].symbol(), "1", "the share follows: 100%");
    assert_eq!(buf[(x + 2, y)].fg, Color::Reset, "not the border's colour");
    // graphics mode: the images are still sent, and the compass sits on the border outside them
    with_iterm2(&mut a);
    assert_eq!(images(&a, 140, 44).len(), 3);
    let f = frame(&a, 140, 44);
    let (_, coronal, _) = a.pointer.hits.borrow().panes.iter().find(|h| h.0 == Plane::Coronal).copied().unwrap();
    assert!(row(&f, coronal.bottom() - 1).contains(" g │ 100% ─╯"), "{f}");
}

/// Where the last frame drew a button for `code` (the first one), if anywhere.
fn button(a: &App, code: KeyCode) -> Option<ratatui::layout::Rect> {
    a.pointer.hits.borrow().keys.iter().find(|k| k.1.code == code).map(|k| k.0)
}

/// Click the button the last frame drew for `code`.
fn click_button(a: &mut App, code: KeyCode) {
    let r = button(a, code).unwrap_or_else(|| panic!("no button for {code:?}"));
    click_at(a, r);
}

fn click_at(a: &mut App, r: ratatui::layout::Rect) {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    mouse(a, K::Down(MouseButton::Left), r.x, r.y);
    mouse(a, K::Up(MouseButton::Left), r.x, r.y);
}

#[test]
fn footer_hints_are_buttons() {
    let mut a = app(1);
    let text = draw_once(&a, 140, 40);
    let foot = text.lines().last().unwrap().to_string();
    // every button sits on the footer's row, over the key it names
    for (r, k) in a.pointer.hits.borrow().keys.iter() {
        assert_eq!(r.y, 39, "{k:?}");
        let under: String = foot.chars().skip(r.x as usize).take(r.width as usize).collect();
        assert!(!under.is_empty() && under.trim() == under, "{k:?} over {under:?}: text, not padding");
        if let KeyCode::Char(c) = k.code
            && under.chars().count() == 1
        {
            assert_eq!(under, c.to_string(), "a one-glyph button is its key");
        }
    }
    // c: next colour map; the description of a one-key hint works too
    let cmap = a.display.cmap;
    click_button(&mut a, KeyCode::Char('c'));
    assert_ne!(a.display.cmap, cmap);
    let colors = foot.find("colors").unwrap();
    let col = foot[..colors].chars().count() as u16;
    a.display.cmap = cmap;
    click_at(&mut a, ratatui::layout::Rect::new(col + 2, 39, 1, 1));
    assert_ne!(a.display.cmap, cmap, "clicking the word `colors` presses c");
    // i: the header panel
    draw_once(&a, 140, 40);
    click_button(&mut a, KeyCode::Char('i'));
    assert_eq!(a.panels.meta, Some(voxbox_core::app::Meta::Header));
    // ?: help, which any click closes
    draw_once(&a, 140, 40);
    click_button(&mut a, KeyCode::Char('?'));
    assert!(a.panels.show_help);
    draw_once(&a, 140, 40);
    assert!(a.pointer.hits.borrow().keys.is_empty(), "nothing under help is a button");
    click_at(&mut a, ratatui::layout::Rect::new(3, 3, 1, 1));
    assert!(!a.panels.show_help);
    // q: quit
    draw_once(&a, 140, 40);
    click_button(&mut a, KeyCode::Char('q'));
    assert!(a.req.quit);
}

#[test]
fn zoom_card_hints_are_buttons() {
    let mut a = app(1);
    press(&mut a, "z");
    let text = draw_once(&a, 140, 40);
    let side_x = a.pointer.hits.borrow().zoom_thumb.expect("sidebar drawn").pane.x;
    // the card's buttons (the sidebar's, not the footer's): each over the key it names
    let card: Vec<_> = a.pointer.hits.borrow().keys.iter().filter(|k| k.0.x >= side_x && k.0.y < 39).copied().collect();
    let codes: Vec<KeyCode> = card.iter().map(|k| k.1.code).collect();
    for c in [KeyCode::Char('+'), KeyCode::Char('-'), KeyCode::Char('0'), KeyCode::Char('f'), KeyCode::Esc] {
        assert!(codes.contains(&c), "{c:?} in {codes:?}");
    }
    for (r, k) in &card {
        let line = text.lines().nth(r.y as usize).unwrap();
        let under: String = line.chars().skip(r.x as usize).take(r.width as usize).collect();
        assert!(!under.is_empty() && under.trim() == under, "{k:?} over {under:?}");
    }
    let card_button = |a: &App, code: KeyCode| {
        a.pointer.hits.borrow().keys.iter().find(|k| k.1.code == code && k.0.x >= side_x && k.0.y < 39).unwrap().0
    };
    // + zooms in, 0 fits again, Esc leaves the zoom view
    let r = card_button(&a, KeyCode::Char('+'));
    click_at(&mut a, r);
    assert!(a.layout.zooms[0].factor > 1.0);
    draw_once(&a, 140, 40);
    let r = card_button(&a, KeyCode::Char('0'));
    click_at(&mut a, r);
    assert_eq!(a.layout.zooms[0].factor, 1.0);
    draw_once(&a, 140, 40);
    let r = card_button(&a, KeyCode::Esc);
    click_at(&mut a, r);
    assert!(a.layout.zoom.is_none());
}

#[test]
fn hints_dropped_for_width_are_not_buttons() {
    let a = app(1);
    draw_once(&a, 60, 30);
    let codes: Vec<KeyCode> = a.pointer.hits.borrow().keys.iter().map(|k| k.1.code).collect();
    assert!(codes.contains(&KeyCode::Char('?')) && codes.contains(&KeyCode::Char('q')));
    assert!(!codes.contains(&KeyCode::Char('g')), "{codes:?}");
}

#[test]
fn the_go_to_prompt_has_only_its_own_buttons() {
    let mut a = app(1);
    press(&mut a, "L :");
    draw_once(&a, 160, 40);
    let codes: Vec<KeyCode> = a.pointer.hits.borrow().keys.iter().map(|k| k.1.code).collect();
    assert_eq!(codes, [KeyCode::Enter, KeyCode::Enter, KeyCode::Esc, KeyCode::Esc], "key and word of each");
    click_button(&mut a, KeyCode::Esc);
    assert!(a.modes.goto.is_none());
}

#[test]
fn double_click_toggles_the_zoom_view() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = app(1);
    draw_once(&a, 140, 40);
    let axial = a.pointer.hits.borrow().panes.iter().find(|(p, _, _)| *p == Plane::Coronal).unwrap().1;
    let (c, r) = (axial.x + axial.width / 2, axial.y + axial.height / 2);
    // two clicks far apart in time: just the cursor
    mouse(&mut a, K::Down(MouseButton::Left), c, r);
    mouse(&mut a, K::Up(MouseButton::Left), c, r);
    a.pointer.last_click = a.pointer.last_click.map(|(t, c, r)| (t - voxbox_core::app::DOUBLE_CLICK * 2, c, r));
    mouse(&mut a, K::Down(MouseButton::Left), c, r);
    mouse(&mut a, K::Up(MouseButton::Left), c, r);
    assert_eq!(a.layout.zoom, None);
    // a double-click: the zoom view on that pane
    mouse(&mut a, K::Down(MouseButton::Left), c, r);
    mouse(&mut a, K::Up(MouseButton::Left), c, r);
    assert_eq!(a.layout.zoom, Some(Plane::Coronal));
    // and in the zoom view, back to all panes
    draw_once(&a, 140, 40);
    let main = a.pointer.hits.borrow().zoom_main.unwrap().pane;
    let (c, r) = (main.x + main.width / 2, main.y + main.height / 2);
    for _ in 0..2 {
        mouse(&mut a, K::Down(MouseButton::Left), c, r);
        mouse(&mut a, K::Up(MouseButton::Left), c, r);
    }
    assert_eq!(a.layout.zoom, None);
}

#[test]
fn the_button_under_the_pointer_is_highlighted() {
    use ratatui::style::Modifier;
    use voxbox_core::input::MouseEventKind as K;
    let mut a = app(1);
    draw_once(&a, 140, 40);
    let b = button(&a, KeyCode::Char('c')).unwrap();
    mouse(&mut a, K::Moved, b.x, b.y);
    assert_eq!(a.pointer.hover, Some((b.x, b.y)));
    let mut term = Terminal::new(TestBackend::new(140, 40)).unwrap();
    term.draw(|f| voxbox_core::ui::draw(f, &a)).unwrap();
    let buf = term.backend().buffer();
    assert!(buf[(b.x, b.y)].modifier.contains(Modifier::REVERSED));
    assert!(!buf[(b.x + 2, b.y)].modifier.contains(Modifier::REVERSED), "only the button");
}

#[test]
fn with_no_file_open_the_choices_are_buttons() {
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    a.set_files(Vec::new());
    let text = draw_once(&a, 100, 30);
    let (y, line) = text.lines().enumerate().find(|(_, l)| l.contains("open a file")).unwrap();
    let x = line[..line.find("open a file").unwrap()].chars().count() as u16;
    click_at(&mut a, ratatui::layout::Rect::new(x + 3, y as u16, 1, 1));
    assert!(a.files.picker.is_some(), "the picker opened");
}

// ---- jump mode ----

/// The cursor in the axial pane's display coordinates (x right, y down, as drawn).
fn axial_xy(a: &App) -> (usize, usize) {
    Plane::Axial.cursor_xy(a.vol.as_ref().unwrap().canon.dims, a.nav.cursor, a.display.radiological)
}

#[test]
fn jump_mode_moves_the_cursor_with_every_label_and_narrows_the_grid() {
    // the axial slice of the phantom is 24×28 voxels
    let mut a = app(1);
    let k = a.nav.cursor[2];
    press(&mut a, "'");
    let j = a.modes.jump.as_ref().expect("jump mode on");
    assert_eq!((j.plane, j.grid.region.width(), j.grid.region.height()), (Plane::Axial, 24.0, 28.0));
    assert!(j.deadline.is_none(), "the first grid waits");
    let t0 = std::time::Instant::now();
    a.tick(t0 + std::time::Duration::from_secs(60));
    assert!(a.modes.jump.is_some());
    // the top-left label: the cursor is there at once, and the axial slice stays
    press(&mut a, "a");
    assert_eq!((axial_xy(&a), a.nav.cursor[2]), ((0, 0), k));
    assert!(a.modes.jump.as_ref().unwrap().deadline.is_some());
    // Backspace takes it back, Esc puts the cursor where it was before '
    press(&mut a, "Backspace");
    assert_eq!(a.nav.cursor, a.modes.jump.as_ref().unwrap().origin);
    let start = a.nav.cursor;
    press(&mut a, "9");
    assert_eq!(axial_xy(&a), (23, 27), "the bottom-right label: the last voxels");
    press(&mut a, "Esc");
    assert!(a.modes.jump.is_none());
    assert_eq!(a.nav.cursor, start);
    // three picks of the middle-ish label: each is finer, and the third is as fine as it gets, so it ends
    press(&mut a, "' o");
    assert_eq!(axial_xy(&a), (9, 11), "'o' is at (2/5 of 24, 2/5 of 28)");
    press(&mut a, "o");
    assert_eq!(axial_xy(&a), (8, 10));
    assert!(a.modes.jump.is_some());
    press(&mut a, "o");
    assert!(a.modes.jump.is_none(), "the next grid would be under 2 voxels across");
    // labels are not keys: q picks, it doesn't quit; Enter keeps the cursor
    press(&mut a, "' q");
    assert!(!a.req.quit && a.modes.jump.is_some());
    let at = a.nav.cursor;
    press(&mut a, "Enter");
    assert!(a.modes.jump.is_none() && !a.req.quit);
    assert_eq!(a.nav.cursor, at);
}

#[test]
fn jump_mode_ends_by_itself_after_a_pick_and_on_a_click() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = app(1);
    press(&mut a, "' h");
    let at = a.nav.cursor;
    let now = std::time::Instant::now();
    assert!(a.jump_wait(now).unwrap() <= a.modes.jump_timeout);
    a.tick(now);
    assert!(a.modes.jump.is_some(), "not yet");
    a.tick(now + a.modes.jump_timeout + std::time::Duration::from_millis(1));
    assert!(a.modes.jump.is_none());
    assert_eq!(a.nav.cursor, at, "the cursor stays where the pick put it");
    // a click ends it too, and then puts the cursor where it was clicked as usual
    press(&mut a, "'");
    draw_once(&a, 120, 40);
    let (c, r, _) = {
        let h = a.pointer.hits.borrow();
        let (_, _, g) = h.panes.iter().find(|(p, _, _)| *p == Plane::Axial).copied().unwrap();
        let g = g.unwrap();
        (g.x0.floor() as u16, g.y0.floor() as u16, g)
    };
    mouse(&mut a, K::Down(MouseButton::Left), c, r);
    assert!(a.modes.jump.is_none());
    assert_eq!(axial_xy(&a), (0, 0));
    // no volume, no jump mode
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    press(&mut a, "'");
    assert!(a.modes.jump.is_none());
}

#[test]
fn jump_mode_in_the_zoom_view_covers_what_is_in_view_and_the_magnifier_takes_the_sidebar() {
    let mut a = app(1);
    press(&mut a, "z");
    drawn(&a);
    press(&mut a, "+ + +");
    drawn(&a);
    let r = main_view(&a).region;
    press(&mut a, "'");
    let g = a.modes.jump.as_ref().unwrap().grid;
    assert!((g.region.x0 - r.x0.max(0.0)).abs() < 1e-9 && (g.region.x1 - r.x1.min(24.0)).abs() < 1e-9);
    // the magnifier takes the sidebar from the start, framed on the grid (the part of the slice in view), and
    // the zoomed view stays as it is through the picks
    for keys in ["", "o", "o"] {
        press(&mut a, keys);
        drawn(&a);
        assert_eq!(main_view(&a).region, r);
        let h = a.pointer.hits.borrow();
        let (m, g) = h.jump_mag.expect("the magnifier is open");
        assert!(m.x >= main_view(&a).pane.right(), "beside the view: {m:?}");
        assert!(h.zoom_thumb.is_none(), "in place of the overview");
        // the grid's corners are inside the magnifier's image
        let gr = a.modes.jump.as_ref().unwrap().grid.region;
        for (x, y) in [(gr.x0, gr.y0), (gr.x1, gr.y1)] {
            let (c, r) = (g.x0 + x / g.sw as f64 * g.w, g.y0 + y / g.sh as f64 * g.h);
            assert!(c >= m.x as f64 && c <= m.right() as f64 && r >= m.y as f64 && r <= m.bottom() as f64, "{keys:?}");
        }
    }
    // when jump mode ends the sidebar is back
    press(&mut a, "Enter");
    drawn(&a);
    assert_eq!(main_view(&a).region, r);
    assert!(a.pointer.hits.borrow().jump_mag.is_none() && a.pointer.hits.borrow().zoom_thumb.is_some());
    assert_eq!(a.layout.zoom, Some(Plane::Axial));
}

#[test]
fn jump_mode_in_the_zoom_view_covers_the_zoom_as_it_is_not_as_last_drawn() {
    let mut a = app(1);
    press(&mut a, "z");
    drawn(&a);
    press(&mut a, "+ + +");
    drawn(&a);
    // a zoom key and ' in the same batch: no redraw between them
    press(&mut a, "+ '");
    let g = a.modes.jump.as_ref().unwrap().grid.region;
    press(&mut a, "Esc");
    drawn(&a);
    let r = main_view(&a).region;
    let on = |lo: f64, hi: f64, n: f64| (lo.max(0.0), hi.min(n));
    assert_eq!((g.x0, g.x1), on(r.x0, r.x1, 24.0), "{g:?} vs shown {r:?}");
    assert_eq!((g.y0, g.y1), on(r.y0, r.y1, 28.0), "{g:?} vs shown {r:?}");
}

#[test]
fn quote_again_ends_jump_mode_and_alt_letters_are_not_labels() {
    let mut a = app(1);
    press(&mut a, "' h");
    let at = a.nav.cursor;
    press(&mut a, "'");
    assert!(a.modes.jump.is_none());
    assert_eq!(a.nav.cursor, at, "the cursor stays where the pick put it");
    // ' on the first grid: off again, nothing moved
    press(&mut a, "' '");
    assert!(a.modes.jump.is_none());
    assert_eq!(a.nav.cursor, at);
    // Alt with a label picks nothing
    press(&mut a, "'");
    a.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT));
    assert_eq!(a.nav.cursor, at);
    assert!(a.modes.jump.as_ref().unwrap().history.is_empty());
}

/// A 200×200×20 volume: an axial slice big enough for jump mode's magnifier to open.
fn big_app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([200, 200, 20, 1], DType::I16, synth::diag([200, 200, 20], [-100.0, 100.0, 10.0]));
    let p = synth::write_phantom(&dir.path().join("big.nii"), &s).unwrap();
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    v.path = "data/big.nii".into();
    let mut a = App::new("big.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(v));
    a
}

/// Drawn at 160×60: the axial pane (its rect and image geometry), the planes shown, and the magnifier's rect.
#[allow(clippy::type_complexity)]
fn jump_layout(a: &App) -> ((ratatui::layout::Rect, (f64, f64, f64, f64)), Vec<Plane>, Option<ratatui::layout::Rect>) {
    draw_once(a, 160, 60);
    let h = a.pointer.hits.borrow();
    let (_, r, g) = h.panes.iter().find(|(p, _, _)| *p == Plane::Axial).copied().unwrap();
    let g = g.unwrap();
    ((r, (g.x0, g.y0, g.w, g.h)), h.panes.iter().map(|p| p.0).collect(), h.jump_mag.map(|m| m.0))
}

#[test]
fn jump_mode_opens_a_magnifier_beside_the_pane_and_the_pane_stays_still() {
    let mut a = big_app();
    let (axial, planes, _) = jump_layout(&a);
    assert_eq!(planes.len(), 3);
    // from the first grid on: the magnifier over the other panes, the axial pane as it was
    press(&mut a, "'");
    let (at, shown, mag) = jump_layout(&a);
    assert_eq!(at, axial);
    let m = mag.expect("the magnifier is open");
    assert!(!m.intersects(axial.0), "{m:?} beside {:?}", axial.0);
    assert!(shown.len() < 3, "the panes under it are not drawn: {shown:?}");
    for keys in ["o", "o", "Backspace", "o"] {
        press(&mut a, keys);
        assert_eq!(jump_layout(&a), (axial, shown.clone(), Some(m)), "after {keys}");
    }
    // when jump mode ends all three panes are back
    press(&mut a, "Enter");
    assert_eq!(jump_layout(&a), (axial, planes, None));
}

#[test]
fn a_click_in_the_magnifier_puts_the_cursor_there_and_ends_jump_mode() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = big_app();
    press(&mut a, "' o o");
    jump_layout(&a);
    let (m, g) = a.pointer.hits.borrow().jump_mag.unwrap();
    let (col, row) = (m.x + m.width / 2 + 3, m.y + m.height / 2 - 2);
    let want = g.voxel(col, row);
    mouse(&mut a, K::Down(MouseButton::Left), col, row);
    assert!(a.modes.jump.is_none());
    assert_eq!(Plane::Axial.cursor_xy(a.vol.as_ref().unwrap().canon.dims, a.nav.cursor, a.display.radiological), want);
    // no drag goes on from it, and a second click is not a double-click
    let at = a.nav.cursor;
    mouse(&mut a, K::Drag(MouseButton::Left), col + 5, row + 3);
    assert_eq!(a.nav.cursor, at);
    assert!(a.pointer.last_click.is_none());
}

#[test]
fn with_no_room_beside_it_the_pane_magnifies_in_place() {
    let mut a = big_app();
    a.nav.visible = [true, false, false];
    let (axial, _, _) = jump_layout(&a);
    press(&mut a, "'");
    // pick until the labels would crowd: never a magnifier, the pane itself magnifies
    let mut magnified = false;
    for _ in 0..4 {
        press(&mut a, "o");
        let (at, _, mag) = jump_layout(&a);
        assert!(mag.is_none());
        magnified |= at.1.2 > axial.1.2 * 1.5;
    }
    assert!(a.modes.jump.is_some() && magnified);
    press(&mut a, "Enter");
    assert_eq!(jump_layout(&a).0, axial);
}

#[test]
fn with_images_the_magnifier_is_an_image_too_and_the_screen_is_redrawn_when_it_closes() {
    let mut a = big_app();
    with_iterm2(&mut a);
    press(&mut a, "' o o");
    let before = images(&a, 160, 60).len();
    assert!(a.pointer.hits.borrow().jump_mag.is_some());
    assert!(before >= 2, "the pane and the magnifier: {before}");
    a.req.clear = false;
    press(&mut a, "Enter");
    assert!(a.req.clear, "the images under the magnifier are sent again");
    // a jump with no room for the magnifier doesn't redraw everything
    a.nav.visible = [true, false, false];
    images(&a, 160, 60);
    a.req.clear = false;
    press(&mut a, "' o");
    images(&a, 160, 60);
    assert!(a.pointer.hits.borrow().jump_mag.is_none());
    press(&mut a, "Enter");
    assert!(!a.req.clear);
}

#[test]
fn snapshot_jump_magnifier() {
    let mut a = big_app();
    press(&mut a, "' o o");
    insta::assert_snapshot!(frame(&a, 160, 50));
}

#[test]
fn snapshot_jump_mode() {
    let mut a = app(1);
    press(&mut a, "'");
    insta::assert_snapshot!(frame(&a, 120, 40));
}

#[test]
fn a_message_takes_the_footers_hints_for_a_while() {
    let mut a = app(1);
    let until = std::time::Instant::now() + voxbox_core::app::FLASH_TIME;
    a.panels.flash =
        Some(voxbox_core::app::Flash { text: "saved ./phantom_axial_014.png".into(), error: false, until });
    let text = frame(&a, 100, 30);
    let last = text.lines().last().unwrap();
    assert!(last.contains("saved ./phantom_axial_014.png") && !last.contains("help"), "{last}");
    assert!(a.flash_wait(until - std::time::Duration::from_secs(1)).is_some());
    a.tick(until);
    let last = frame(&a, 100, 30).lines().last().unwrap().to_string();
    assert!(!last.contains("saved") && last.contains("help"), "{last}");
}

/// The lightbox's tiles as last drawn: the slice each shows.
fn tiles(a: &App) -> Vec<usize> {
    a.pointer.hits.borrow().tiles.iter().map(|t| t.0).collect()
}

#[test]
fn lightbox_keys() {
    let mut a = app(1);
    let n = Plane::Axial.normal();
    press(&mut a, "m");
    assert!(a.layout.lightbox.is_some() && a.layout.zoom.is_none());
    assert_eq!(a.shown(), vec![Plane::Axial]);
    frame(&a, 120, 36);
    let t = tiles(&a);
    assert!(t.len() > 2, "{t:?}");
    // evenly spaced over the slices with data, first and last included
    let ext = voxbox_core::render::lightbox::extent(a.vol.as_deref().unwrap(), 0).unwrap();
    assert_eq!((t[0], *t.last().unwrap()), ext[n]);
    assert!(ext[n].0 > 0 || ext[n].1 < 25, "the phantom has empty slices at an end: {ext:?}");
    // ↑ from between two tiles: the next one up; then a tile at a time; End / Home: the last / first
    a.nav.cursor[n] = t[1] + 1;
    press(&mut a, "Up");
    assert_eq!(a.nav.cursor[n], t[2]);
    press(&mut a, "Up Down Down");
    assert_eq!(a.nav.cursor[n], t[1]);
    press(&mut a, "End");
    assert_eq!(a.nav.cursor[n], *t.last().unwrap());
    press(&mut a, "Home");
    assert_eq!(a.nav.cursor[n], t[0]);
    // l / j: along the grid, a row down
    let cols = a.pointer.hits.borrow().lb_cols as usize;
    press(&mut a, "l j");
    assert_eq!(a.nav.cursor[n], t[(1 + cols).min(t.len() - 1)]);
    // - : more, smaller tiles; + : fewer, bigger; 0: automatic again
    press(&mut a, "-");
    assert_eq!(a.layout.lightbox.unwrap().cols, Some(cols as u16 + 1));
    frame(&a, 120, 36);
    assert!(tiles(&a).len() >= t.len());
    press(&mut a, "+ +");
    frame(&a, 120, 36);
    assert!(tiles(&a).len() < t.len());
    press(&mut a, "0");
    assert_eq!(a.layout.lightbox.unwrap().cols, None);
    // Tab / 2: another plane, still in the lightbox
    press(&mut a, "Tab");
    assert_eq!((a.nav.active, a.layout.lightbox.is_some()), (Plane::Coronal, true));
    // x does nothing here; z: the zoom view on the cursor's slice
    press(&mut a, "x");
    assert_eq!(a.nav.visible, [true; 3]);
    a.nav.cursor[Plane::Coronal.normal()] = 7;
    press(&mut a, "z");
    assert_eq!(
        (a.layout.lightbox, a.layout.zoom, a.nav.cursor[Plane::Coronal.normal()]),
        (None, Some(Plane::Coronal), 7)
    );
    // m from the zoom view: the lightbox instead; Esc: back to the panes
    press(&mut a, "m");
    assert_eq!((a.layout.lightbox.is_some(), a.layout.zoom), (true, None));
    press(&mut a, "Esc");
    assert_eq!((a.layout.lightbox, a.layout.zoom, a.req.quit), (None, None, false));
}

#[test]
fn lightbox_mouse() {
    use voxbox_core::input::{MouseButton, MouseEventKind as K};
    let mut a = app(1);
    press(&mut a, "m");
    frame(&a, 120, 36);
    let (sl, r) = {
        let h = a.pointer.hits.borrow();
        (h.tiles[2].0, h.tiles[2].1)
    };
    // a click on a tile: its slice, and the point under the pointer
    mouse(&mut a, K::Down(MouseButton::Left), r.x + r.width / 2, r.y + r.height / 2);
    mouse(&mut a, K::Up(MouseButton::Left), r.x + r.width / 2, r.y + r.height / 2);
    assert_eq!(a.nav.cursor[Plane::Axial.normal()], sl);
    // the wheel: a tile at a time
    let next = a.pointer.hits.borrow().tiles[3].0;
    mouse(&mut a, K::ScrollUp, r.x + 1, r.y + 1);
    assert_eq!(a.nav.cursor[Plane::Axial.normal()], next);
    // a double-click: the zoom view there
    a.pointer.last_click = None;
    mouse(&mut a, K::Down(MouseButton::Left), r.x + 1, r.y + 1);
    mouse(&mut a, K::Up(MouseButton::Left), r.x + 1, r.y + 1);
    mouse(&mut a, K::Down(MouseButton::Left), r.x + 1, r.y + 1);
    assert_eq!((a.layout.lightbox, a.layout.zoom, a.nav.cursor[Plane::Axial.normal()]), (None, Some(Plane::Axial), sl));
    // a double-click on the zoomed view: back to the lightbox it came from, the cursor still on that slice
    frame(&a, 120, 36);
    let main = a.pointer.hits.borrow().zoom_main.unwrap().pane;
    let (c, r) = (main.x + main.width / 2, main.y + main.height / 2);
    a.pointer.last_click = None;
    for _ in 0..2 {
        mouse(&mut a, K::Down(MouseButton::Left), c, r);
        mouse(&mut a, K::Up(MouseButton::Left), c, r);
    }
    assert_eq!((a.layout.lightbox.is_some(), a.layout.zoom, a.nav.cursor[Plane::Axial.normal()]), (true, None, sl));
}

/// Esc and Backspace go back to the view the current one was opened from: zoom → lightbox → panes, and the other
/// way round; and the lightbox opens again with the tile size it had.
#[test]
fn back_to_the_previous_view() {
    use voxbox_core::app::View;
    let mut a = app(1);
    let n = Plane::Axial.normal();
    // panes → lightbox (smaller tiles) → zoom on a tile → Esc: the lightbox, as it was
    press(&mut a, "m");
    frame(&a, 120, 36);
    press(&mut a, "-");
    let cols = a.layout.lightbox.unwrap().cols;
    assert!(cols.is_some());
    let sl = tiles(&a)[2];
    a.nav.cursor[n] = sl;
    press(&mut a, "z");
    assert_eq!((a.view(), a.layout.back.clone()), (View::Zoom, vec![View::Panes, View::Lightbox]));
    assert!(frame(&a, 120, 36).contains("lightbox"), "the hints say where Esc goes");
    press(&mut a, "Esc");
    assert_eq!((a.view(), a.layout.lightbox.unwrap().cols, a.nav.cursor[n]), (View::Lightbox, cols, sl));
    // Backspace does the same, and from the lightbox goes on to the panes (and no further)
    press(&mut a, "z Backspace");
    assert_eq!(a.view(), View::Lightbox);
    press(&mut a, "Backspace");
    assert_eq!((a.view(), a.layout.back.clone()), (View::Panes, vec![]));
    press(&mut a, "Backspace Esc");
    assert_eq!((a.view(), a.req.quit), (View::Panes, false));
    // the other way round: panes → zoom → lightbox → Esc: the zoom view, on the same plane; Esc: the panes
    press(&mut a, "2 z m");
    assert_eq!(a.view(), View::Lightbox);
    press(&mut a, "Esc");
    assert_eq!(a.layout.zoom, Some(Plane::Coronal));
    press(&mut a, "Esc");
    assert_eq!(a.view(), View::Panes);
    // to and fro doesn't pile up a trail: a view already on the way back is gone back to
    press(&mut a, "m z m z m z");
    assert_eq!(a.layout.back, vec![View::Panes, View::Lightbox]);
    press(&mut a, "Esc Esc");
    assert_eq!(a.view(), View::Panes);
    // the lightbox keeps its tile size closed and opened again (m twice); 0 is automatic again
    press(&mut a, "1 m");
    assert_eq!(a.layout.lightbox.unwrap().cols, cols);
    press(&mut a, "0 m m");
    assert_eq!(a.layout.lightbox.unwrap().cols, None);
    // X: all panes, with nothing to go back to
    press(&mut a, "z X");
    assert_eq!((a.view(), a.layout.back.clone()), (View::Panes, vec![]));
}

#[test]
fn lightbox_sends_one_image_per_tile() {
    let mut a = app(1);
    with_iterm2(&mut a);
    press(&mut a, "m");
    let imgs = images(&a, 120, 40);
    assert_eq!(imgs.len(), tiles(&a).len(), "{imgs:?}");
    assert!(imgs.len() > 3);
}

#[test]
fn snapshot_lightbox() {
    let mut a = app(1);
    press(&mut a, "m");
    frame(&a, 120, 36);
    press(&mut a, "Up");
    insta::assert_snapshot!(frame(&a, 120, 36));
}

#[test]
fn display_convention_toggles_say_what_changed() {
    let mut a = app(1);
    press(&mut a, "R");
    assert!(a.display.radiological);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.text.starts_with("radiological")));
    press(&mut a, "R");
    assert!(!a.display.radiological);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.text.starts_with("neurological")));
    press(&mut a, "s");
    assert!(a.display.smooth);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.text.starts_with("bilinear")));
}

#[test]
fn volume_keys_on_a_3d_image_say_what_they_are_for() {
    let mut a = app(1);
    let cursor = a.nav.cursor;
    press(&mut a, "Right");
    assert_eq!(a.nav.cursor, cursor);
    assert!(a.panels.flash.as_ref().is_some_and(|f| f.text.contains("4D") && f.text.contains("h l")));
    // a 4D image steps without a message
    let mut a = app(4);
    press(&mut a, "Right");
    assert_eq!(a.nav.t, 1);
    assert!(a.panels.flash.is_none());
}

#[test]
fn the_window_shows_as_a_colour_bar_when_the_header_has_room() {
    let a = app(1);
    // 100 columns: no room, the window reads `gray 0 … 919`
    let text = frame(&a, 100, 30);
    assert!(text.lines().next().unwrap().contains("gray 0 … 919"), "{text}");
    // 140: a bar of the colour map instead, part of the button that opens the window box
    let text = frame(&a, 140, 30);
    let head = text.lines().next().unwrap();
    assert!(head.contains("gray 0 ████████ 919"), "{head}");
    let col = head.chars().position(|c| c == '█').unwrap() as u16;
    let hit = a.pointer.hits.borrow().header_window.unwrap();
    assert!(hit.x <= col && col + 8 <= hit.right() && head.chars().count() as u16 > hit.right());
}
