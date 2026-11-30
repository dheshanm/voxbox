//! Key handling and whole-frame snapshots (text only: the image cells show as half blocks, so these pin layout,
//! titles, labels and status lines; image content is covered by tests/vol.rs).

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use voxbox::app::App;
use voxbox::render::Plane;
use voxbox::render::cmap::ColorMode;
use voxbox::vol::synth::{self, Spec};
use voxbox::vol::{DType, Volume};

fn phantom(nt: usize) -> Box<Volume> {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Spec::new([24, 28, 26, nt], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    s.descrip = "test phantom".into();
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    Box::new(Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap())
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
            s => KeyCode::Char(s.chars().next().unwrap()),
        };
        a.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

fn frame(a: &App, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox::ui::draw(f, a)).unwrap();
    let buf = term.backend().buffer();
    (0..rows)
        .map(|y| (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn pane_focus_hide_and_maximise() {
    let mut a = app(1);
    assert_eq!(a.active, Plane::Axial);
    press(&mut a, "Tab");
    assert_eq!(a.active, Plane::Coronal);
    press(&mut a, "BackTab BackTab");
    assert_eq!(a.active, Plane::Sagittal);

    // hide sagittal: focus moves on, sagittal is skipped by Tab
    press(&mut a, "x");
    assert_eq!(a.visible, [true, true, false]);
    assert_eq!(a.active, Plane::Axial);
    press(&mut a, "Tab Tab");
    assert_eq!(a.active, Plane::Axial);
    // the last visible pane can't be hidden
    press(&mut a, "x x x");
    assert_eq!(a.visible.iter().filter(|v| **v).count(), 1);
    // focusing a hidden pane by number shows it
    press(&mut a, "3");
    assert!(a.visible[2]);
    assert_eq!(a.active, Plane::Sagittal);
    press(&mut a, "X");
    assert_eq!(a.visible, [true; 3]);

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
    assert_eq!(a.cursor, [12, 14, 13]);
    press(&mut a, "Up Up k");
    assert_eq!(a.cursor, [12, 14, 16]); // axial steps S
    press(&mut a, "2 Down");
    assert_eq!(a.cursor, [12, 13, 16]); // coronal steps A
    press(&mut a, "3 PgUp PgUp PgUp");
    assert_eq!(a.cursor[0], 23); // sagittal steps R, clamped
    press(&mut a, "Home");
    assert_eq!(a.cursor[0], 0);
    press(&mut a, "End");
    assert_eq!(a.cursor[0], 23);
    press(&mut a, "Right Right l");
    assert_eq!(a.t, 3);
    press(&mut a, "]");
    assert_eq!(a.t, 4);
    press(&mut a, "[ Left");
    assert_eq!(a.t, 0);
}

#[test]
fn help_closes_on_any_key_and_q_quits() {
    let mut a = app(1);
    press(&mut a, "?");
    assert!(a.show_help);
    press(&mut a, "Up");
    assert!(!a.show_help);
    assert_eq!(a.cursor[2], 13, "key that closes help is not applied");
    press(&mut a, "q");
    assert!(a.quit);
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
fn snapshot_maximised_sagittal_4d() {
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

#[test]
fn snapshot_error() {
    let mut a = App::new("missing.nii.gz".into(), ColorMode::TrueColor, 2.0);
    a.error = Some("missing.nii.gz: No such file or directory (os error 2)".into());
    insta::assert_snapshot!(frame(&a, 100, 20));
}

fn with_iterm2(a: &mut App) {
    let mut picker = ratatui_image::picker::Picker::halfblocks();
    picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
    a.set_gfx(Some(voxbox::render::gfx::Gfx::new(picker)), None);
}

/// Cells that start an iTerm2 inline image, with the image's pixel size.
fn images(a: &App, cols: u16, rows: u16) -> Vec<(u16, u16, String)> {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox::ui::draw(f, a)).unwrap();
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
    assert!(text.lines().last().unwrap().contains("g half-blocks"), "{text}");

    // g switches to half blocks (and asks for a full redraw so the images are cleared)
    press(&mut a, "g");
    assert!(a.graphics().is_none());
    assert!(std::mem::take(&mut a.clear));
    assert!(images(&a, 120, 40).is_empty());
    press(&mut a, "g");
    assert_eq!(images(&a, 120, 40).len(), 3);

    // closing help over images asks for a full redraw; s toggles smoothing
    press(&mut a, "? Esc");
    assert!(a.clear && !a.quit);
    assert!(a.smooth);
    press(&mut a, "s");
    assert!(!a.smooth);
    // maximised: one image, larger
    press(&mut a, "z");
    assert_eq!(images(&a, 120, 40).len(), 1);
}

#[test]
fn without_graphics_g_does_nothing() {
    let mut a = app(1);
    press(&mut a, "g");
    assert!(a.graphics().is_none() && !a.clear);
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
        a.set_gfx(Some(voxbox::render::gfx::Gfx::new(picker)), None);
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        let mut draw = |a: &App| image_cells(term.draw(|f| voxbox::ui::draw(f, a)).unwrap().buffer);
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
        assert_eq!((cells.len(), erases(&cells)), (1, 1), "{proto:?} after zoom");
        press(&mut a, "Up");
        let cells = draw(&a);
        assert_eq!(erases(&cells), 0, "{proto:?} step while zoomed");
    }
}
