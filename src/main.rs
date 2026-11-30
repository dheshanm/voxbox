use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use color_eyre::eyre::{Result, eyre};
use crossbeam_channel::{Receiver, after, never, select, tick, unbounded};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use crossterm::execute;
use tracing_subscriber::EnvFilter;

use voxbox::app::{App, Settle};
use voxbox::render::cmap::ColorMode;
use voxbox::render::gfx::{self, Choice};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Colors {
    Auto,
    Truecolor,
    #[value(name = "256")]
    Ansi256,
}

/// View a NIfTI volume in the terminal: axial, coronal and sagittal panes through one cursor; step slices and
/// volumes, show/hide/maximise panes. Reads .nii, .nii.gz and .hdr/.img (NIfTI-1, NIfTI-2, Analyze).
#[derive(Parser, Debug)]
#[command(version = voxbox::VERSION, about)]
struct Args {
    /// Image to open (.nii, .nii.gz, .hdr, .img).
    #[arg(required_unless_present = "detect")]
    file: Option<PathBuf>,

    /// Terminal image protocol for full-resolution slices. `auto` uses one when the terminal confirms support
    /// and falls back to half blocks otherwise (`g` switches while running).
    #[arg(long, value_enum, default_value_t = Graphics::Auto)]
    graphics: Graphics,

    /// Colour depth. `auto` uses truecolor when the terminal advertises it (COLORTERM), else 256 colours.
    #[arg(long, value_enum, default_value_t = Colors::Auto)]
    color: Colors,

    /// Font cell height / width. 2.0 suits most fonts; adjust if images look squashed or stretched.
    #[arg(long, default_value_t = 2.0)]
    cell_aspect: f64,

    /// Interpolate (bilinear) when enlarging instead of showing crisp voxels (`s` switches while running).
    #[arg(long)]
    smooth: bool,

    /// Don't capture the mouse (keeps the terminal's own text selection; no click/scroll/drag in voxbox).
    #[arg(long)]
    no_mouse: bool,

    /// Append a debug log to this file (stdout belongs to the TUI). Filter with RUST_LOG.
    #[arg(long, value_name = "PATH")]
    log: Option<PathBuf>,

    /// Print the header and derived orientation as text and exit (no TUI).
    #[arg(long)]
    dump: bool,

    /// Print what the terminal reports (image protocol, cell size in pixels) and exit.
    #[arg(long)]
    detect: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Graphics {
    Auto,
    Kitty,
    Sixel,
    Iterm2,
    Off,
}

impl From<Graphics> for Choice {
    fn from(g: Graphics) -> Choice {
        match g {
            Graphics::Auto => Choice::Auto,
            Graphics::Kitty => Choice::Kitty,
            Graphics::Sixel => Choice::Sixel,
            Graphics::Iterm2 => Choice::Iterm2,
            Graphics::Off => Choice::Off,
        }
    }
}

fn init_logging(path: &Path) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let f = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
    let (w, guard) = tracing_appender::non_blocking(f);
    tracing_subscriber::fmt()
        .with_writer(w)
        .with_ansi(false)
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    Some(guard)
}

fn main() {
    let _ = color_eyre::install();
    let args = Args::parse();
    if let Err(e) = run(args) {
        eprintln!("voxbox: {e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<()> {
    if args.detect {
        let (g, d) = gfx::detect(args.graphics.into());
        let term = |k: &str| std::env::var(k).unwrap_or_default();
        println!("TERM={} TERM_PROGRAM={} COLORTERM={}", term("TERM"), term("TERM_PROGRAM"), term("COLORTERM"));
        println!("cell size     {}×{} px", d.font.0, d.font.1);
        println!("tmux          {}", d.tmux);
        println!("kitty zlib    {}", d.kitty_compression);
        println!("would draw    {}", g.as_ref().map_or("half-blocks", |g| g.name()));
        if let Some(n) = d.note {
            println!("note          {n}");
        }
        return Ok(());
    }
    let file = args.file.clone().expect("clap requires FILE");
    if file.is_dir() {
        return Err(eyre!("{}: is a directory", file.display()));
    }
    if args.dump {
        let v = voxbox::vol::Volume::open(&file, &Arc::new(AtomicU64::new(0))).map_err(|e| eyre!(e))?;
        print!("{}", voxbox::dump::dump(&v));
        return Ok(());
    }
    if !file.is_file() {
        return Err(eyre!("{}: no such file", file.display()));
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(eyre!("needs a terminal (stdin and stdout); use --dump for text output"));
    }
    let _guard = args.log.as_deref().and_then(init_logging);
    tracing::info!("voxbox {} opening {}", voxbox::VERSION, file.display());

    let mode = match args.color {
        Colors::Auto => ColorMode::detect(),
        Colors::Truecolor => ColorMode::TrueColor,
        Colors::Ansi256 => ColorMode::Ansi256,
    };
    let mut app = App::new(file.display().to_string(), mode, args.cell_aspect.clamp(0.5, 4.0));
    let (tx, rx) = unbounded();
    app.loading = Some(voxbox::load::start(file.clone(), tx));

    let mut terminal = ratatui::init();
    // the graphics query reads the terminal's answers from stdin, so it must finish before the input thread starts
    let (g, d) = gfx::detect(args.graphics.into());
    tracing::info!(
        "graphics: {} (cell {}×{} px, tmux {}, kitty zlib {}){}",
        g.as_ref().map_or("half-blocks", |g| g.name()),
        d.font.0,
        d.font.1,
        d.tmux,
        d.kitty_compression,
        d.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default()
    );
    app.set_gfx(g, d.note);
    app.smooth = args.smooth;
    if !args.no_mouse {
        execute!(std::io::stdout(), EnableMouseCapture)?;
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(std::io::stdout(), DisableMouseCapture);
            prev(info);
        }));
    }

    let (key_tx, key_rx) = unbounded();
    std::thread::Builder::new().name("input".into()).spawn(move || {
        while let Ok(ev) = event::read() {
            if key_tx.send(ev).is_err() {
                break;
            }
        }
    })?;

    let res: Result<()> = (|| {
        // the loader sends one message then hangs up; after that, wait on keys only
        let mut load_rx: Option<Receiver<_>> = Some(rx);
        let progress = tick(Duration::from_millis(100));
        let none = never();
        let no_tick = never();
        let mut settle = Settle::default();
        loop {
            // after a resize: no drawing until the size has been stable for a moment, then one full redraw
            if settle.settled(Instant::now()) {
                app.clear = true;
            }
            if !settle.pending() {
                tracing::debug!("frame (full redraw: {})", app.clear);
                voxbox::ui::frame(&mut terminal, &mut app)?;
            }
            let lrx = load_rx.as_ref().unwrap_or(&none);
            let ptick = if app.loading.is_some() { &progress } else { &no_tick };
            let wake = settle.wait(Instant::now()).map_or_else(never, after);
            select! {
                recv(key_rx) -> ev => handle(&mut app, &mut settle, ev?),
                recv(lrx) -> m => match m {
                    Ok(m) => app.on_msg(m),
                    Err(_) => load_rx = None,
                },
                recv(ptick) -> _ => {}
                recv(wake) -> _ => {}
            }
            // apply queued keys before redrawing, so held-down arrows don't lag behind
            while let Ok(ev) = key_rx.try_recv() {
                handle(&mut app, &mut settle, ev);
            }
            if app.quit {
                return Ok(());
            }
        }
    })();
    if !args.no_mouse {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
    }
    ratatui::restore();
    res
}

fn handle(app: &mut App, settle: &mut Settle, ev: Event) {
    tracing::debug!("event {ev:?}");
    match ev {
        Event::Key(k) if k.kind != KeyEventKind::Release => app.handle_key(k),
        Event::Mouse(m) => app.handle_mouse(m),
        Event::Resize(..) => settle.resized(Instant::now()),
        _ => {}
    }
}
