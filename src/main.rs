use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use color_eyre::eyre::{Result, eyre};
use crossbeam_channel::{Receiver, never, select, tick, unbounded};
use crossterm::event::{self, Event, KeyEventKind};
use tracing_subscriber::EnvFilter;

use voxbox::app::App;
use voxbox::render::cmap::ColorMode;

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
    file: PathBuf,

    /// Colour depth. `auto` uses truecolor when the terminal advertises it (COLORTERM), else 256 colours.
    #[arg(long, value_enum, default_value_t = Colors::Auto)]
    color: Colors,

    /// Font cell height / width. 2.0 suits most fonts; adjust if images look squashed or stretched.
    #[arg(long, default_value_t = 2.0)]
    cell_aspect: f64,

    /// Append a debug log to this file (stdout belongs to the TUI). Filter with RUST_LOG.
    #[arg(long, value_name = "PATH")]
    log: Option<PathBuf>,

    /// Print the header and derived orientation as text and exit (no TUI).
    #[arg(long)]
    dump: bool,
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
    if args.dump {
        let v = voxbox::vol::Volume::open(&args.file, &Arc::new(AtomicU64::new(0))).map_err(|e| eyre!(e))?;
        print!("{}", voxbox::dump::dump(&v));
        return Ok(());
    }
    if !args.file.is_file() {
        return Err(eyre!("{}: no such file", args.file.display()));
    }
    let _guard = args.log.as_deref().and_then(init_logging);
    tracing::info!("voxbox {} opening {}", voxbox::VERSION, args.file.display());

    let mode = match args.color {
        Colors::Auto => ColorMode::detect(),
        Colors::Truecolor => ColorMode::TrueColor,
        Colors::Ansi256 => ColorMode::Ansi256,
    };
    let mut app = App::new(args.file.display().to_string(), mode, args.cell_aspect.clamp(0.5, 4.0));
    let (tx, rx) = unbounded();
    app.loading = Some(voxbox::load::start(args.file.clone(), tx));

    let (key_tx, key_rx) = unbounded();
    std::thread::Builder::new().name("input".into()).spawn(move || {
        while let Ok(ev) = event::read() {
            if key_tx.send(ev).is_err() {
                break;
            }
        }
    })?;

    let mut terminal = ratatui::init();
    let res: Result<()> = (|| {
        // the loader sends one message then hangs up; after that, wait on keys only
        let mut load_rx: Option<Receiver<_>> = Some(rx);
        let progress = tick(Duration::from_millis(100));
        let none = never();
        let no_tick = never();
        loop {
            terminal.draw(|f| voxbox::ui::draw(f, &app))?;
            let lrx = load_rx.as_ref().unwrap_or(&none);
            let ptick = if app.loading.is_some() { &progress } else { &no_tick };
            select! {
                recv(key_rx) -> ev => handle(&mut app, ev?),
                recv(lrx) -> m => match m {
                    Ok(m) => app.on_msg(m),
                    Err(_) => load_rx = None,
                },
                recv(ptick) -> _ => {}
            }
            // apply queued keys before redrawing, so held-down arrows don't lag behind
            while let Ok(ev) = key_rx.try_recv() {
                handle(&mut app, ev);
            }
            if app.quit {
                return Ok(());
            }
        }
    })();
    ratatui::restore();
    res
}

fn handle(app: &mut App, ev: Event) {
    if let Event::Key(k) = ev
        && k.kind != KeyEventKind::Release
    {
        app.handle_key(k);
    }
}
