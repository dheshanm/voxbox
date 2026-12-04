//! Chrome colours and `NO_COLOR`. A test binary of its own: `theme::set_plain` is process-wide, and the other
//! binaries' frames must keep their colours.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use voxbox::app::App;
use voxbox::render::cmap::ColorMode;
use voxbox::ui::theme;
use voxbox::vol::synth::{self, Spec};
use voxbox::vol::{DType, Volume};

fn app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([24, 28, 26, 1], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    let v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    let mut a = App::new("phantom.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(Box::new(v));
    a
}

fn draw(a: &App, cols: u16, rows: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox::ui::draw(f, a)).unwrap();
    term.backend().buffer().clone()
}

/// The xterm-256 colours used in row `y` (chrome is drawn in indexed colours, images in RGB).
fn indexed(buf: &Buffer, y: u16) -> Vec<Color> {
    let mut out = Vec::new();
    for x in 0..buf.area.width {
        let c = &buf[(x, y)];
        for col in [c.fg, c.bg] {
            if matches!(col, Color::Indexed(_)) && !out.contains(&col) {
                out.push(col);
            }
        }
    }
    out
}

#[test]
fn colours_mean_one_thing_and_no_color_drops_them() {
    // the shells are kept clear of the chrome colours, so a shell is never taken for a key, a letter or a warning
    theme::set_plain(false);
    for chrome in [theme::accent(), theme::label_fg(), theme::warn(), theme::crit()] {
        assert!(!theme::SHELLS.contains(&chrome), "{chrome:?} is also a shell colour");
    }
    // headings are not in the accent (which means "this responds")
    assert_eq!(theme::heading().fg, None);
    let mut a = app();
    a.show_menu = true;
    let buf = draw(&a, 100, 30);
    // the menubar (row 0) and header (row 1) set their own text colour on their own background
    for y in [0, 1] {
        assert_eq!(buf[(0, y)].bg, theme::header_bg());
        assert_eq!(buf[(0, y)].fg, theme::header_fg());
    }

    theme::set_plain(true);
    assert_eq!(theme::accent(), Color::Reset);
    assert!(theme::chosen().add_modifier.contains(Modifier::REVERSED));
    assert!(theme::row_bg().add_modifier.contains(Modifier::REVERSED));
    let buf = draw(&a, 100, 30);
    // menubar, header, the active pane's title row and the footer: no chrome colour left
    for y in [0, 1, 2, 29] {
        assert!(indexed(&buf, y).is_empty(), "row {y}: {:?}", indexed(&buf, y));
    }
    theme::set_plain(false);
}
