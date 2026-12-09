use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use clap::Parser;
use color_eyre::eyre::{Result, eyre};
use crossbeam_channel::{after, never, select, tick, unbounded};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::execute;
use tracing_subscriber::EnvFilter;
use voxbox::cli::{Args, Colors};
use voxbox::term;
use voxbox_core::app::{App, Settle};
use voxbox_core::input::KeyEventKind;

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
        let choice = args.graphics.into();
        let (_, d) = term::detect(choice);
        let color_auto = matches!(args.color, Colors::Auto);
        let env = voxbox::detect::Env::current();
        print!(
            "{}",
            voxbox::detect::report(
                &d,
                choice,
                d.protocol.map(term::protocol_name),
                args.color.mode(),
                color_auto,
                &env
            )
        );
        return Ok(());
    }
    // directories and (quoted) globs are expanded here; plain files are kept as given
    let args_s: Vec<String> = args.files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let (files, bad) = voxbox_core::files::expand_all(&args_s);
    if args.dump {
        if files.is_empty() && bad.is_empty() {
            return Err(eyre!("--dump needs files to read"));
        }
        for e in &bad {
            eprintln!("voxbox: {e}");
        }
        return dump(&files, bad.len(), args.json);
    }
    let share = voxbox::cli::share_from_env().map_err(|e| eyre!(e))?;
    if args.link {
        let share = share.ok_or_else(|| eyre!("--link: set VOXBOX_SHARE_URL to the web viewer's address"))?;
        if files.is_empty() && bad.is_empty() {
            return Err(eyre!("--link needs files to link to"));
        }
        for e in &bad {
            eprintln!("voxbox: {e}");
        }
        for f in &files {
            println!("{}", args.link(f, &share).map_err(|e| eyre!(e))?);
        }
        return if bad.is_empty() {
            Ok(())
        } else {
            Err(eyre!("{} of {} not found", bad.len(), files.len() + bad.len()))
        };
    }
    if !args.snapshot.is_empty() {
        if files.is_empty() && bad.is_empty() {
            return Err(eyre!("--snapshot needs files to read"));
        }
        for e in &bad {
            eprintln!("voxbox: {e}");
        }
        return snapshot(&args, &files, bad.len());
    }
    if !bad.is_empty() {
        return Err(eyre!(bad.join("\nvoxbox: ")));
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(eyre!("needs a terminal (stdin and stdout); use --dump for text output"));
    }
    let _guard = args.log.as_deref().and_then(init_logging);
    tracing::info!("voxbox {} opening {} file(s)", voxbox_core::VERSION, files.len());

    // NO_COLOR (no-color.org): chrome in the terminal's own colours; the images keep theirs
    voxbox_core::ui::theme::set_plain(std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()));
    let mut app = App::new(String::new(), args.color.mode(), args.cell_aspect.clamp(0.5, 4.0));
    // nothing given: the welcome screen (`o` opens the file browser), with the menus at hand
    app.set_files(files);
    // one channel for every load: the loader threads send on clones of `tx`, so `rx` never disconnects
    let (tx, rx) = unbounded();
    let start_load = |app: &mut App| {
        if let Some((path, id)) = app.begin_load() {
            tracing::info!("opening {}", path.display());
            app.loading = Some(voxbox_core::load::start(path, id, tx.clone()));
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
            let l = voxbox_core::load::start_layer(path, id, tx.clone());
            app.layer_started(id, l);
        }
    };
    start_layers(&mut app);
    // directories for the picker's browser, read in the background
    let start_listing = |app: &mut App| {
        if let Some((dir, id)) = app.req.listing.take() {
            tracing::debug!("listing {}", dir.display());
            voxbox_core::load::start_listing(dir, id, tx.clone());
        }
    };
    start_listing(&mut app);

    let mut terminal = ratatui::init();
    // the graphics query reads the terminal's answers from stdin, so it must finish before the input thread starts
    let choice: term::Choice = args.graphics.into();
    let (picker, d) = term::detect(choice);
    let g = picker.map(term::gfx);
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
    // half blocks for want of a better terminal: the help screen points at --detect, which names some
    let note = d.note.or_else(|| {
        (g.is_none() && choice == term::Choice::Auto)
            .then(|| "for full-resolution images, `voxbox --detect` suggests a terminal".to_string())
    });
    app.set_gfx(g, note);
    app.display.smooth = args.smooth;
    app.display.radiological = args.radiological;
    app.display.cmap = args.cmap;
    app.start = args.startup();
    app.modes.jump_timeout = Duration::from_millis(args.jump_timeout);
    app.playback.fps = args.fps;
    app.panels.show_menu = !args.no_menu;
    app.panels.show_strip = args.strip;
    app.host.share = share;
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
                app.req.clear = true;
            }
            if !settle.pending() {
                tracing::debug!("frame (full redraw: {})", app.req.clear);
                voxbox_core::ui::frame(&mut terminal, &mut app)?;
            }
            let ptick = if app.loading.is_some() || !app.stack.loads.is_empty() { &progress } else { &no_tick };
            let wake = settle.wait(Instant::now()).map_or_else(never, after);
            // jump mode ends by itself once no key has come for a while
            let jwake = app.jump_wait(Instant::now()).map_or_else(never, after);
            // and the footer's message goes
            let fwake = app.flash_wait(Instant::now()).map_or_else(never, after);
            // and playback shows the next volume
            let pwake = app.play_wait(Instant::now()).map_or_else(never, after);
            select! {
                recv(key_rx) -> ev => handle(&mut app, &mut settle, ev?),
                recv(rx) -> m => if let Ok(m) = m { app.on_msg(m) },
                recv(ptick) -> _ => {}
                recv(wake) -> _ => {}
                recv(jwake) -> _ => {}
                recv(fwake) -> _ => {}
                recv(pwake) -> _ => {}
            }
            // apply queued keys before redrawing, so held-down arrows don't lag behind
            while let Ok(ev) = key_rx.try_recv() {
                handle(&mut app, &mut settle, ev);
            }
            app.tick(Instant::now());
            if app.req.quit {
                return Ok(());
            }
            // `Y`: the link, to the terminal's clipboard
            if let Some(text) = app.req.clipboard.take() {
                use std::io::Write;
                let mut out = std::io::stdout();
                let _ = out.write_all(term::osc52(&text).as_bytes()).and_then(|()| out.flush());
            }
            // a path / directory / glob typed in the file picker
            if let Some(q) = app.req.expand.take() {
                let r = voxbox_core::files::expand(&q);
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
        Event::Key(k) => {
            if let Some(k) = voxbox::events::key(k).filter(|k| k.kind != KeyEventKind::Release) {
                app.handle_key(k)
            }
        }
        Event::Mouse(m) => app.handle_mouse(voxbox::events::mouse(m)),
        Event::Resize(..) => settle.resized(Instant::now()),
        _ => {}
    }
}

/// `--snapshot`: every snapshot of every file in turn. A file that can't be read or drawn is reported and skipped, as
/// with `--dump`.
fn snapshot(args: &Args, files: &[PathBuf], missing: usize) -> Result<()> {
    use voxbox::print::Printer;
    use voxbox_core::snapshot::Target;
    let one_name = args.snapshot.iter().find_map(|s| match &s.out {
        Target::File(t) if !t.contains("{stem}") => Some(t),
        _ => None,
    });
    if files.len() > 1
        && let Some(t) = one_name
    {
        return Err(eyre!(
            "--snapshot {t}: with several files the name needs {{stem}}, or each would overwrite the last"
        ));
    }
    // drawn in the terminal: ask it about images once (the query needs it on stdin too)
    let to_term = args.snapshot.iter().any(|s| s.out == Target::Stdout) && std::io::stdout().is_terminal();
    let printer = to_term.then(|| Printer {
        picker: if std::io::stdin().is_terminal() { term::detect(args.graphics.into()).0 } else { None },
        mode: args.color.mode(),
        cell_aspect: args.cell_aspect.clamp(0.5, 4.0),
    });
    let mut failed = missing;
    for f in files {
        if let Err(e) = snapshot_file(args, f, printer.as_ref()) {
            eprintln!("voxbox: {e}");
            failed += 1;
        }
    }
    match failed {
        0 => Ok(()),
        n => Err(eyre!("{n} of {} failed", files.len() + missing)),
    }
}

/// `--snapshot` for one file: open it and its layers as the viewer would, then draw and write each snapshot.
fn snapshot_file(args: &Args, f: &Path, printer: Option<&voxbox::print::Printer>) -> Result<(), String> {
    use std::io::Write;
    use voxbox_core::snapshot::{self, Target, View};
    let vol = voxbox_core::vol::Volume::open(f, &Arc::new(AtomicU64::new(0)))?;
    let stem = snapshot::stem(&vol);
    let mut app = App::new(f.display().to_string(), args.color.mode(), args.cell_aspect.clamp(0.5, 4.0));
    app.start = args.startup();
    app.display.cmap = args.cmap;
    app.display.smooth = args.smooth;
    app.set_volume(Box::new(vol));
    for spec in args.overlay.iter().chain(&args.labels) {
        app.add_layer(spec.clone(), false);
    }
    app.load_layers_now()?;
    for spec in &args.snapshot {
        let mut view = View::of(spec);
        view.radiological |= args.radiological;
        // a lightbox drawn in the terminal: as many slices as suit its size, unless told
        if spec.out == Target::Stdout {
            view.term = printer.and_then(|p| p.area());
        }
        let img = snapshot::render(&app, &view).map_err(|e| format!("{}: {e}", f.display()))?;
        match (&spec.out, printer) {
            (Target::File(t), _) => snapshot::save(
                &img,
                Path::new(&snapshot::fill(t, &stem, spec.plane, view.slice_name(&app), app.nav.t)),
            )?,
            (Target::Stdout, Some(p)) => p.print(&img).map_err(|e| e.to_string())?,
            (Target::Stdout, None) => {
                let mut out = std::io::stdout().lock();
                out.write_all(&snapshot::png(&img)?).and_then(|()| out.flush()).map_err(|e| e.to_string())?
            }
        }
    }
    Ok(())
}

/// `--dump`: every file in turn, separated by a blank line (`--json`: one object per line). Unreadable files are reported and skipped; `missing`
/// arguments matched nothing at all.
fn dump(files: &[PathBuf], missing: usize, json: bool) -> Result<()> {
    let mut failed = missing;
    for (i, f) in files.iter().enumerate() {
        match voxbox_core::vol::Volume::open(f, &Arc::new(AtomicU64::new(0))) {
            Ok(v) if json => println!("{}", voxbox_core::dump::json(&v)),
            Ok(v) => {
                if i > 0 {
                    println!();
                }
                print!("{}", voxbox_core::dump::dump(&v));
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
