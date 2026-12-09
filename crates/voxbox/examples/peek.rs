//! Render frames without a terminal, for eyeballing layouts and for screenshots.
//!
//!   FILE=phantom.nii.gz KEYS="2 Up Up z" COLS=160 ROWS=48 cargo run --example peek
//!   FORMAT=html ... > frame.html          (scripts/shot.sh turns that into a PNG)
//!   OUTDIR=frames KEYS="Up | Up | z" ...  one frame per `|`-separated step: frames/000.html, 001.html, …
//!
//! ARGS takes voxbox's own start-up options, e.g. ARGS="--at -10,20,5 --vol 3 --window 0,800 --cmap hot", and loads
//! their layers (`--overlay`, `--labels`) as the viewer would.
//! KEYS is a space-separated list: single characters, or Enter Esc Tab BackTab Space Up Down Left Right PgUp PgDn Home
//! End F10. With OUTDIR, `|` ends a frame: everything before it is drawn, and the next frame carries on from there
//! (scripts/demo.sh renders the README's GIF this way).
//! GRAPHICS=1 renders the panes as images (encoded as iTerm2 inline PNGs at 10×20 px cells, which the HTML output
//! lays over their cells), i.e. exactly the pixels voxbox would send to a graphics-capable terminal.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use clap::Parser;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::{Color, Modifier};
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};

use voxbox_core::app::App;
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::vol::Volume;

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
        "F10" => KeyCode::F(10),
        "Space" => KeyCode::Char(' '),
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
    let args_env = env("ARGS", "");
    let args = voxbox::cli::Args::try_parse_from(
        ["voxbox"].into_iter().chain(args_env.split_whitespace()).chain([file.as_str()]),
    )
    .unwrap_or_else(|e| e.exit());
    app.start = args.startup();
    app.display.cmap = args.cmap;
    app.panels.show_menu = !args.no_menu;
    app.panels.show_strip = args.strip;
    app.display.smooth = args.smooth;
    app.display.radiological = args.radiological;
    match Volume::open(std::path::Path::new(&file), &Arc::new(AtomicU64::new(0))) {
        Ok(v) => app.set_volume(Box::new(v)),
        Err(e) => app.error = Some(e),
    }
    for spec in args.overlay.iter().chain(&args.labels) {
        app.add_layer(spec.clone(), false);
    }
    if let Err(e) = app.load_layers_now() {
        eprintln!("layer: {e}");
        std::process::exit(1);
    }
    if env("GRAPHICS", "0") == "1" {
        let mut picker = ratatui_image::picker::Picker::halfblocks();
        picker.set_protocol_type(ratatui_image::picker::ProtocolType::Iterm2);
        app.set_gfx(Some(voxbox::term::gfx(picker)), None);
    }
    let as_html = env("FORMAT", "text") == "html";
    let frame = |app: &App| -> String {
        let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        term.draw(|f| voxbox_core::ui::draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        if as_html {
            html(buf)
        } else {
            (0..rows)
                .map(|y| {
                    let line: String = (0..cols).map(|x| buf[(x, y)].symbol().to_string()).collect();
                    format!("{}\n", line.trim_end())
                })
                .collect()
        }
    };
    let keys = env("KEYS", "");
    let Ok(outdir) = std::env::var("OUTDIR") else {
        for k in keys.split_whitespace() {
            app.handle_key(key(k));
        }
        print!("{}", frame(&app));
        return;
    };
    std::fs::create_dir_all(&outdir).unwrap();
    for (i, step) in keys.split('|').enumerate() {
        for k in step.split_whitespace() {
            app.handle_key(key(k));
        }
        let out = format!("{outdir}/{i:03}.{}", if as_html { "html" } else { "txt" });
        std::fs::write(&out, frame(&app)).unwrap();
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
        "<!doctype html><meta charset=utf-8><style>body{margin:0;background:#1a1a1a}pre img{position:absolute;image-rendering:auto}pre{position:relative;margin:0;padding:8px;font:13px/1.2 Menlo,'DejaVu Sans Mono',monospace;color:#d4d4d4}pre span{display:inline-block;width:1ch;height:1.2em;overflow:hidden;vertical-align:top}</style><pre>",
    );
    let a = buf.area;
    let mut imgs = String::new();
    for y in 0..a.height {
        for x in 0..a.width {
            let c = &buf[(x, y)];
            // an iTerm2 inline image starts in this cell: lay the PNG over the cells it covers (10×20 px cells)
            if let Some(i) = c.symbol().find("]1337;File=") {
                let seq = &c.symbol()[i..];
                // sizes are in cells ("width=40"), or pixels at 10×20 px cells ("width=400px")
                let cells = |k: &str, px_per_cell: f64| -> f64 {
                    let v = &seq[seq.find(k).unwrap() + k.len()..];
                    let v = &v[..v.find([';', ':']).unwrap()];
                    match v.strip_suffix("px") {
                        Some(px) => px.parse::<f64>().unwrap() / px_per_cell,
                        None => v.parse().unwrap(),
                    }
                };
                let (w, h) = (cells("width=", 10.0), cells("height=", 20.0));
                let data = &seq[seq.find(':').unwrap() + 1..seq.find('\x07').unwrap()];
                imgs.push_str(&format!(
                    "<img src=\"data:image/png;base64,{data}\" style=\"left:calc(8px + {x}ch);top:calc(8px + {}em);width:{w}ch;height:{}em\">",
                    y as f64 * 1.2,
                    h * 1.2
                ));
                s.push_str("<span> </span>");
                continue;
            }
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
    s.push_str(&imgs);
    s.push_str("</pre>");
    s
}
