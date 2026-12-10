//! voxbox-server: the web viewer (`crates/voxbox-web`) served next to the data, so a link opens a file on this
//! server's disk: `https://voxbox.lab.org/?open=/data/bids/sub-01/anat/sub-01_T1w.nii.gz&at=0,-20,10`.
//!
//! The server only reads. It has no sign-in of its own: put it behind a sign-in proxy (Authentik, oauth2-proxy, …)
//! and bind it where only the proxy can reach it (127.0.0.1, the default). See README.md.
//!
//! - `GET /api/v1/info`: the version, the mounts and roots, where the file browser starts, and where FreeSurfer's
//!   colour table is (`--freesurfer-home`), as links name them.
//! - `GET /api/v1/list?path=P[&ancestors=N][&recursive=1]`: listings for the page (`share::Fs::listings`).
//! - `GET /api/v1/raw?path=P`: a file's bytes as stored (a `.gz` stays compressed: the page decompresses it), with
//!   Range requests and ETags.
//! - `GET /api/v1/series?path=P`: the files of the DICOM series P belongs to, in its folder (the page can't read
//!   their headers without fetching them all, and a folder may hold many series).
//! - anything else: the web viewer.

pub mod share;
pub mod web;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;
use tower_http::services::ServeFile;

/// How far up `list` goes for a file's sidecars by default (voxbox looks up to five folders for the dataset root).
const ANCESTORS: usize = 6;

/// What the server runs with.
pub struct Config {
    pub fs: share::Fs,
    /// Where the file browser starts (a path as links name it).
    pub start: Option<String>,
    /// The web viewer from a folder (else the one built in, if any).
    pub web_dir: Option<PathBuf>,
    /// A request header that names the signed-in user (set by the proxy), for the log.
    pub user_header: Option<String>,
    /// FreeSurfer's colour table (`$FREESURFER_HOME/FreeSurferColorLUT.txt`) as links name it, for FreeSurfer label
    /// maps opened without `lut=`.
    pub freesurfer_lut: Option<String>,
}

type Shared = Arc<Config>;

/// The server's routes.
pub fn router(cfg: Config) -> Router {
    let cfg = Arc::new(cfg);
    Router::new()
        .route("/api/v1/info", get(info))
        .route("/api/v1/list", get(list))
        .route("/api/v1/raw", get(raw))
        .route("/api/v1/series", get(series))
        .fallback(web::serve)
        .with_state(cfg)
}

#[derive(Serialize)]
struct Info {
    version: &'static str,
    mounts: Vec<String>,
    roots: Vec<String>,
    start: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    freesurfer_lut: Option<String>,
}

async fn info(State(cfg): State<Shared>) -> Json<Info> {
    Json(Info {
        version: voxbox_core::VERSION,
        mounts: cfg.fs.mount_names(),
        roots: cfg.fs.root_names(),
        start: cfg.start.clone().unwrap_or_else(|| cfg.fs.default_start()),
        freesurfer_lut: cfg.freesurfer_lut.clone(),
    })
}

#[derive(Deserialize)]
struct ListQuery {
    path: String,
    ancestors: Option<usize>,
    #[serde(default)]
    recursive: Option<String>,
}

#[derive(Serialize)]
struct ListReply {
    /// The path is a file (its folder was listed).
    file: bool,
    dirs: Vec<share::Listing>,
    /// The recursive listing stopped early.
    truncated: bool,
}

async fn list(State(cfg): State<Shared>, headers: HeaderMap, Query(q): Query<ListQuery>) -> Response {
    let recursive = q.recursive.as_deref().is_some_and(|r| r == "1" || r == "true");
    let ancestors = q.ancestors.unwrap_or(ANCESTORS).min(32);
    log(&cfg, &headers, "list", &q.path);
    let path = q.path.clone();
    let c = cfg.clone();
    let r = tokio::task::spawn_blocking(move || c.fs.listings(&path, ancestors, recursive)).await;
    match r {
        Ok(Ok((file, dirs, truncated))) => no_store(Json(ListReply { file, dirs, truncated }).into_response()),
        Ok(Err(e)) => error(e),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Deserialize)]
struct RawQuery {
    path: String,
}

async fn raw(State(cfg): State<Shared>, Query(q): Query<RawQuery>, req: Request) -> Response {
    log(&cfg, req.headers(), "read", &q.path);
    let c = cfg.clone();
    let path = q.path.clone();
    let real = match tokio::task::spawn_blocking(move || c.fs.file(&path)).await {
        Ok(Ok((real, _))) => real,
        Ok(Err(e)) => return error(e),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let Ok(mut res) = ServeFile::new(real).oneshot(req).await;
    let h = res.headers_mut();
    // as stored: never `Content-Encoding` (the viewer decompresses `.gz` itself), never guessed at
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    res.into_response()
}

#[derive(Serialize)]
struct SeriesReply {
    files: Vec<String>,
}

/// The files of the DICOM series `path` belongs to, among those in its folder (it among them): the browser can't
/// tell without fetching every file there, and a folder can hold many series. Just `path` if it isn't DICOM.
async fn series(State(cfg): State<Shared>, headers: HeaderMap, Query(q): Query<RawQuery>) -> Response {
    log(&cfg, &headers, "series", &q.path);
    let c = cfg.clone();
    let path = q.path.clone();
    let r = tokio::task::spawn_blocking(move || -> Result<Vec<String>, share::Error> {
        let (real, _) = c.fs.file(&path)?;
        let Some(uid) = voxbox_core::vol::dicom::series_uid(&real) else { return Ok(vec![path]) };
        let (_, dirs, _) = c.fs.listings(&path, 0, false)?;
        let mut files = Vec::new();
        if let Some(d) = dirs.first() {
            let at = if d.path == "/" { "" } else { d.path.as_str() };
            for e in d.entries.iter().filter(|e| !e.dir) {
                let served = format!("{at}/{}", e.name);
                let same =
                    c.fs.file(&served)
                        .is_ok_and(|(r, _)| voxbox_core::vol::dicom::series_uid(&r).as_ref() == Some(&uid));
                if same || served == path {
                    files.push(served);
                }
            }
        }
        if !files.contains(&path) {
            files.push(path);
        }
        Ok(files)
    })
    .await;
    match r {
        Ok(Ok(files)) => no_store(Json(SeriesReply { files }).into_response()),
        Ok(Err(e)) => error(e),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn error(e: share::Error) -> Response {
    match e {
        share::Error::NotFound => (StatusCode::NOT_FOUND, "not found").into_response(),
        share::Error::BadPath(why) => (StatusCode::BAD_REQUEST, why).into_response(),
    }
}

fn no_store(mut r: Response) -> Response {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// Who read what (the user as the proxy names them, when `--user-header` says where).
fn log(cfg: &Config, headers: &HeaderMap, what: &str, path: &str) {
    let user = cfg.user_header.as_deref().and_then(|h| headers.get(h)).and_then(|v| v.to_str().ok()).unwrap_or("-");
    tracing::info!(user, "{what} {path}");
}
