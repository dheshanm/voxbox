//! Chrome colours and `NO_COLOR`. A test binary of its own: `theme::set_plain` is process-wide, and the other
//! binaries' frames must keep their colours.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use voxbox_core::app::App;
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::ui::theme;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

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
    term.draw(|f| voxbox_core::ui::draw(f, a)).unwrap();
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
    a.panels.show_menu = true;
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
    // the mark (welcome screen, About box) is left out: in one colour it would only be a hexagon
    let mut welcome = App::new(String::new(), ColorMode::TrueColor, 2.0);
    for about in [false, true] {
        welcome.panels.show_about = about;
        let buf = draw(&welcome, 100, 30);
        assert!(!buf.content.iter().any(|c| matches!(c.symbol(), "▀" | "▄")), "about: {about}");
    }
    theme::set_plain(false);
    let buf = draw(&welcome, 100, 30);
    assert!(buf.content.iter().any(|c| c.symbol() == "▀"), "with colours the About box has its mark");
}

/// sRGB colour as seen with full deuteranopia or protanopia (Machado et al. 2009, severity 1, in linear RGB).
fn simulate(rgb: [u8; 3], m: [[f64; 3]; 3]) -> [f64; 3] {
    let lin = |c: u8| {
        let c = c as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let srgb = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        255.0 * if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    };
    let l = rgb.map(lin);
    std::array::from_fn(|i| srgb((0..3).map(|j| m[i][j] * l[j]).sum()))
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

#[test]
fn axis_colours_stay_apart_for_colour_blindness_and_from_the_accent() {
    use voxbox_core::render::cmap::PLANE_RGB;
    const DEUTAN: [[f64; 3]; 3] =
        [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]];
    const PROTAN: [[f64; 3]; 3] =
        [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]];
    for m in [DEUTAN, PROTAN] {
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            let d = dist(simulate(PLANE_RGB[a], m), simulate(PLANE_RGB[b], m));
            assert!(d >= 80.0, "axes {a} and {b} only {d:.0} apart");
        }
    }
    // the accent (violet, xterm 141) is not taken for an axis
    let accent = [175.0, 135.0, 255.0];
    for c in PLANE_RGB {
        assert!(dist(accent, c.map(f64::from)) >= 100.0, "{c:?} too close to the accent");
    }
}

#[test]
fn pane_names_take_their_plane_colour_only_with_plane_colours() {
    let mut a = app();
    let axial = theme::axis(2, ColorMode::TrueColor);
    let name_fg = |a: &App| {
        let buf = draw(a, 100, 30);
        // row 1: the panes' top borders, `┏ 1 Axial · Superior · …`
        let row: String = (0..100).map(|x| buf[(x, 1)].symbol().to_string()).collect();
        let x = row.chars().position(|c| c == 'A').unwrap() as u16;
        (buf[(x - 2, 1)].fg, buf[(x, 1)].fg, buf[(x + 6, 1)].fg)
    };
    assert!(a.display.plane_colors, "on by default");
    let (digit, name, rest) = name_fg(&a);
    assert_eq!((digit, name), (axial, axial), "`1 Axial` in the axial (z) colour");
    assert_ne!(rest, axial, "the rest of the title in the title style");
    a.display.plane_colors = false;
    let (digit, name, _) = name_fg(&a);
    assert!(digit != axial && name != axial);
}
