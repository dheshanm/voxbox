use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use clap::Parser;
use color_eyre::eyre::{Result, eyre};
use crossbeam_channel::{after, never, select, tick, unbounded};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind};
use crossterm::execute;
use tracing_subscriber::EnvFilter;

use voxbox::app::{App, Purpose, Settle};
use voxbox::cli::{Args, Colors};
use voxbox::render::cmap::ColorMode;
use voxbox::render::gfx;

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
    if let Some(shell) = args.completions {
        voxbox::cli::completions(shell, &mut std::io::stdout());
        return Ok(());
    }
    if args.man {
        voxbox::cli::man(&mut std::io::stdout())?;
        return Ok(());
    }
    if args.detect {
        let (g, d) = gfx::detect(args.graphics.into());
        let term = |k: &str| std::env::var(k).unwrap_or_default();
        println!("TERM={} TERM_PROGRAM={} COLORTERM={}", term("TERM"), term("TERM_PROGRAM"), term("COLORTERM"));
        println!("cell size     {}×{} px", d.font.0, d.font.1);
        println!("tmux          {}", d.tmux);
        println!("terminal      {}", d.terminal.as_deref().unwrap_or("(no XTVERSION answer)"));
        println!("kitty zlib    {}", d.kitty_compression);
        println!("would draw    {}", g.as_ref().map_or("half-blocks", |g| g.name()));
        if let Some(n) = d.note {
            println!("note          {n}");
        }
        return Ok(());
    }
    // directories and (quoted) globs are expanded here; plain files are kept as given
    let args_s: Vec<String> = args.files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let (files, bad) = voxbox::files::expand_all(&args_s);
    if args.dump {
        if files.is_empty() && bad.is_empty() {
            return Err(eyre!("--dump needs files to read"));
        }
        for e in &bad {
            eprintln!("voxbox: {e}");
        }
        return dump(&files, bad.len(), args.json);
    }
    if !bad.is_empty() {
        return Err(eyre!(bad.join("\nvoxbox: ")));
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(eyre!("needs a terminal (stdin and stdout); use --dump for text output"));
    }
    let _guard = args.log.as_deref().and_then(init_logging);
    tracing::info!("voxbox {} opening {} file(s)", voxbox::VERSION, files.len());

    let mode = match args.color {
        Colors::Auto => ColorMode::detect(),
        Colors::Truecolor => ColorMode::TrueColor,
        Colors::Ansi256 => ColorMode::Ansi256,
    };
    let mut app = App::new(String::new(), mode, args.cell_aspect.clamp(0.5, 4.0));
    let cold = files.is_empty();
    app.set_files(files);
    // nothing given: start in the file browser
    if cold {
        app.open_picker(Purpose::Open);
    }
    // one channel for every load: the loader threads send on clones of `tx`, so `rx` never disconnects
    let (tx, rx) = unbounded();
    let start_load = |app: &mut App| {
        if let Some((path, id)) = app.begin_load() {
            tracing::info!("opening {}", path.display());
            app.loading = Some(voxbox::load::start(path, id, tx.clone()));
        }
    };
    start_load(&mut app);
    // layers load alongside (overlays below labels, each kind in command-line order)
    for spec in args.overlay.iter().chain(&args.labels) {
        app.add_layer(spec.clone(), false);
    }
    let start_layers = |app: &mut App| {
        for (path, id) in app.begin_layer_loads() {
            tracing::info!("opening layer {}", path.display());
            let l = voxbox::load::start_layer(path, id, tx.clone());
            app.layer_started(id, l);
        }
    };
    start_layers(&mut app);
    // directories for the picker's browser, read in the background
    let start_listing = |app: &mut App| {
        if let Some((dir, id)) = app.want_listing.take() {
            tracing::debug!("listing {}", dir.display());
            voxbox::load::start_listing(dir, id, tx.clone());
        }
    };
    start_listing(&mut app);

    let mut terminal = ratatui::init();
    // the graphics query reads the terminal's answers from stdin, so it must finish before the input thread starts
    let (g, d) = gfx::detect(args.graphics.into());
    tracing::info!(
        "graphics: {} (cell {}×{} px, tmux {}, terminal {}, kitty zlib {}){}",
        g.as_ref().map_or("half-blocks", |g| g.name()),
        d.font.0,
        d.font.1,
        d.tmux,
        d.terminal.as_deref().unwrap_or("?"),
        d.kitty_compression,
        d.note.as_deref().map(|n| format!(": {n}")).unwrap_or_default()
    );
    app.set_gfx(g, d.note);
    app.smooth = args.smooth;
    app.cmap = args.cmap;
    app.start = args.startup();
    app.jump_timeout = Duration::from_millis(args.jump_timeout);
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
        let progress = tick(Duration::from_millis(100));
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
            let ptick = if app.loading.is_some() || !app.layer_loads.is_empty() { &progress } else { &no_tick };
            let wake = settle.wait(Instant::now()).map_or_else(never, after);
            // jump mode ends by itself once no key has come for a while
            let jwake = app.jump_wait(Instant::now()).map_or_else(never, after);
            select! {
                recv(key_rx) -> ev => handle(&mut app, &mut settle, ev?),
                recv(rx) -> m => if let Ok(m) = m { app.on_msg(m) },
                recv(ptick) -> _ => {}
                recv(wake) -> _ => {}
                recv(jwake) -> _ => {}
            }
            // apply queued keys before redrawing, so held-down arrows don't lag behind
            while let Ok(ev) = key_rx.try_recv() {
                handle(&mut app, &mut settle, ev);
            }
            app.tick(Instant::now());
            if app.quit {
                return Ok(());
            }
            // a path / directory / glob typed in the file picker
            if let Some(q) = app.expand.take() {
                let r = voxbox::files::expand(&q);
                app.on_expanded(r);
            }
            // `n` / `p` / the picker, or a finished load that had been superseded: start the file that is waiting
            start_load(&mut app);
            // layers added from the panel
            start_layers(&mut app);
            // a directory the browser moved to
            start_listing(&mut app);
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
    // a key that comes after jump mode's time is up is an ordinary key, not a label of the grid that was showing
    app.tick(Instant::now());
    match ev {
        Event::Key(k) if k.kind != KeyEventKind::Release => app.handle_key(k),
        Event::Mouse(m) => app.handle_mouse(m),
        Event::Resize(..) => settle.resized(Instant::now()),
        _ => {}
    }
}

/// `--dump`: every file in turn, separated by a blank line (`--json`: one object per line). Unreadable files are reported and skipped; `missing`
/// arguments matched nothing at all.
fn dump(files: &[PathBuf], missing: usize, json: bool) -> Result<()> {
    let mut failed = missing;
    for (i, f) in files.iter().enumerate() {
        match voxbox::vol::Volume::open(f, &Arc::new(AtomicU64::new(0))) {
            Ok(v) if json => println!("{}", voxbox::dump::json(&v)),
            Ok(v) => {
                if i > 0 {
                    println!();
                }
                print!("{}", voxbox::dump::dump(&v));
            }
            Err(e) => {
                eprintln!("voxbox: {e}");
                failed += 1;
            }
        }
    }
    match failed {
        0 => Ok(()),
        n => Err(eyre!("{n} of {} could not be read", files.len() + missing)),
    }
}
