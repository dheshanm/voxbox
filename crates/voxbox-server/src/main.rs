use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::EnvFilter;
use voxbox_server::{Config, router, share::Fs};

/// Serve voxbox's web viewer next to your data, so a link opens a file on this server's disk
/// (`https://host/?open=/data/x.nii.gz`). Read-only, with no sign-in of its own: put it behind a sign-in proxy and
/// keep it on 127.0.0.1 (README.md).
#[derive(Parser, Debug)]
#[command(name = "voxbox-server", version = voxbox_core::VERSION, about)]
struct Args {
    /// Share the files under DIR by their own absolute paths (`/data/bids/…`), so a link names the path you would
    /// type on the server. `--root /` shares everything this server's user can read (but the denied folders).
    #[arg(long, value_name = "DIR")]
    root: Vec<PathBuf>,

    /// Share the files under DIR as `/NAME/…`, keeping where DIR really is out of links.
    #[arg(long, value_name = "NAME=DIR", value_parser = parse_mount)]
    mount: Vec<(String, PathBuf)>,

    /// Where the file browser starts, as links name it (default: the first mount, else the first root).
    #[arg(long, value_name = "PATH")]
    start: Option<String>,

    /// Never serve what is under DIR (added to the system's: /proc, /sys, /dev, /etc, /root, /boot, /run, /var/log,
    /// /var/lib, …).
    #[arg(long, value_name = "DIR")]
    deny: Vec<PathBuf>,

    /// Leave out the default denied folders.
    #[arg(long)]
    no_default_deny: bool,

    /// Serve hidden files and folders (`.name`) too; by default they are neither listed nor served.
    #[arg(long)]
    allow_hidden: bool,

    /// Address to listen on. Keep it on 127.0.0.1 behind a sign-in proxy: the server checks no one.
    #[arg(long, default_value = "127.0.0.1:8090")]
    bind: SocketAddr,

    /// Serve the web viewer from this folder (`trunk build --release` in crates/voxbox-web makes `dist/`) instead of
    /// the one built in.
    #[arg(long, value_name = "DIR")]
    web_dir: Option<PathBuf>,

    /// A request header the proxy sets to the signed-in user (`X-authentik-username`), logged with each read.
    #[arg(long, value_name = "NAME")]
    user_header: Option<String>,

    /// FreeSurfer's folder: label maps with FreeSurfer names (`aseg`, `aparc`, `wmparc`, `synthseg`) opened without
    /// `lut=` are coloured and named by its FreeSurferColorLUT.txt, which must be shared (under a --root or --mount).
    #[arg(long, value_name = "DIR", env = "FREESURFER_HOME")]
    freesurfer_home: Option<PathBuf>,
}

fn parse_mount(s: &str) -> Result<(String, PathBuf), String> {
    let (name, dir) = s.split_once('=').ok_or("expected NAME=DIR")?;
    Ok((name.to_string(), PathBuf::from(dir)))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    let args = Args::parse();
    if let Err(e) = run(args).await {
        eprintln!("voxbox-server: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Args) -> Result<(), String> {
    let fs = Fs::new(&args.root, &args.mount, &args.deny, !args.no_default_deny, args.allow_hidden)?;
    if let Some(d) = &args.web_dir
        && !d.join("index.html").is_file()
    {
        return Err(format!("--web-dir {}: no index.html there", d.display()));
    }
    if !args.bind.ip().is_loopback() {
        tracing::warn!(
            "listening on {}: anyone who can reach it can read what it shares; keep it behind a sign-in proxy",
            args.bind
        );
    }
    for r in fs.root_names() {
        tracing::info!("sharing {r} (as itself)");
    }
    for m in fs.mount_names() {
        tracing::info!("sharing /{m}");
    }
    let freesurfer_lut = args.freesurfer_home.filter(|h| !h.as_os_str().is_empty()).and_then(|home| {
        let table = home.join("FreeSurferColorLUT.txt");
        let name = fs.name_of(&table);
        match &name {
            Some(n) => tracing::info!("FreeSurfer's colour table: {n}"),
            None if !table.is_file() => {
                tracing::warn!("{}: not there; FreeSurfer label maps get generated colours", table.display())
            }
            None => tracing::warn!(
                "{}: not shared (give a --root or --mount over it); FreeSurfer label maps get generated colours",
                table.display()
            ),
        }
        name
    });
    let app =
        router(Config { fs, start: args.start, web_dir: args.web_dir, user_header: args.user_header, freesurfer_lut });
    let listener = tokio::net::TcpListener::bind(args.bind).await.map_err(|e| format!("{}: {e}", args.bind))?;
    tracing::info!("voxbox-server {} on http://{}/", voxbox_core::VERSION, args.bind);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| e.to_string())
}
