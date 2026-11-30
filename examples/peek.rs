//! Render one frame without a terminal, for eyeballing layouts and for screenshots.
//!
//!   FILE=phantom.nii.gz KEYS="2 Up Up z" COLS=160 ROWS=48 cargo run --example peek
//!   FORMAT=html ... > frame.html          (scripts/shot.sh turns that into a PNG)
//!
//! KEYS is a space-separated list: single characters, or Enter Esc Tab BackTab Up Down Left Right PgUp PgDn Home End.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};

use voxbox::app::App;
use voxbox::render::cmap::ColorMode;
use voxbox::vol::Volume;

fn key(name: &str) -> KeyEvent {
    let code = match name {
        "Enter" => KeyCode::Enter,
        "Esc" => KeyCode::Esc,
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
        s => KeyCode::Char(s.chars().next().unwrap_or(' ')),
    };
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

fn main() {
    let Ok(file) = std::env::var("FILE") else {
        eprintln!("set FILE=<image> (cargo run --example synth -- DIR makes some)");
        std::process::exit(2);
    };
    let cols: u16 = env("COLS", "160").parse().unwrap();
    let rows: u16 = env("ROWS", "48").parse().unwrap();
    let mode = if env("COLORS", "truecolor") == "256" { ColorMode::Ansi256 } else { ColorMode::TrueColor };
    let mut app = App::new(file.clone(), mode, env("CELL_ASPECT", "2.0").parse().unwrap());
    match Volume::open(std::path::Path::new(&file), &Arc::new(AtomicU64::new(0))) {
        Ok(v) => app.set_volume(Box::new(v)),
        Err(e) => app.error = Some(e),
    }
    for k in env("KEYS", "").split_whitespace() {
        app.handle_key(key(k));
    }
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| voxbox::ui::draw(f, &app)).unwrap();
    let buf = term.backend().buffer().clone();
    if env("FORMAT", "text") == "html" {
        print!("{}", html(&buf));
    } else {
        for y in 0..rows {
            let line: String = (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect();
            println!("{}", line.trim_end());
        }
    }
}

fn rgb(c: Color, fg: bool) -> String {
    let xterm = |i: u8| -> (u8, u8, u8) {
        match i {
            0..=15 => [
                (0, 0, 0),
                (205, 49, 49),
                (13, 188, 121),
                (229, 229, 16),
                (36, 114, 200),
                (188, 63, 188),
                (17, 168, 205),
                (229, 229, 229),
                (102, 102, 102),
                (241, 76, 76),
                (35, 209, 139),
                (245, 245, 67),
                (59, 142, 234),
                (214, 112, 214),
                (41, 184, 219),
                (255, 255, 255),
            ][i as usize],
            16..=231 => {
                let i = i - 16;
                let s = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                (s(i / 36), s((i / 6) % 6), s(i % 6))
            }
            _ => {
                let g = 8 + (i - 232) * 10;
                (g, g, g)
            }
        }
    };
    let (r, g, b) = match c {
        Color::Reset => return if fg { "#d4d4d4".into() } else { "#1a1a1a".into() },
        Color::Black => (0, 0, 0),
        Color::White => (255, 255, 255),
        Color::Indexed(i) => xterm(i),
        Color::Rgb(r, g, b) => (r, g, b),
        _ => (212, 212, 212),
    };
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// HTML with each cell as a fixed-size box. Half blocks are drawn as two-colour gradients, because browser fonts
/// leave gaps around block glyphs.
fn html(buf: &ratatui::buffer::Buffer) -> String {
    let mut s = String::from(
        "<!doctype html><meta charset=utf-8><style>body{margin:0;background:#1a1a1a}pre{margin:0;padding:8px;font:13px/1.2 Menlo,'DejaVu Sans Mono',monospace;color:#d4d4d4}pre span{display:inline-block;width:1ch;height:1.2em;overflow:hidden;vertical-align:top}</style><pre>",
    );
    let a = buf.area;
    for y in 0..a.height {
        for x in 0..a.width {
            let c = &buf[(x, y)];
            let bold = if c.modifier.contains(Modifier::BOLD) { "font-weight:bold;" } else { "" };
            let (fg, bg) = (rgb(c.fg, true), rgb(c.bg, false));
            match c.symbol() {
                "▀" => s.push_str(&format!("<span style=\"background:linear-gradient({fg} 50%,{bg} 50%)\"></span>")),
                "▄" => s.push_str(&format!("<span style=\"background:linear-gradient({bg} 50%,{fg} 50%)\"></span>")),
                sym => {
                    let sym = match sym {
                        "<" => "&lt;",
                        ">" => "&gt;",
                        "&" => "&amp;",
                        s => s,
                    };
                    s.push_str(&format!("<span style=\"color:{fg};background:{bg};{bold}\">{sym}</span>"));
                }
            }
        }
        s.push('\n');
    }
    s.push_str("</pre>");
    s
}
