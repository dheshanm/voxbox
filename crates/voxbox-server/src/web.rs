//! The web viewer's files: from `--web-dir`, else built in (feature `embed-web`, from `crates/voxbox-web/dist`).

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tower::ServiceExt;
use tower_http::services::ServeDir;

use crate::Shared;

#[cfg(feature = "embed-web")]
#[derive(rust_embed::Embed)]
#[folder = "../voxbox-web/dist"]
struct Dist;

/// A file of the viewer (`/` is its page).
pub async fn serve(State(cfg): State<Shared>, req: Request) -> Response {
    if let Some(dir) = &cfg.web_dir {
        let Ok(mut res) = ServeDir::new(dir).oneshot(req).await;
        // the page and the worker's fixed names must not be cached stale; ETags make revalidating cheap
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        return res.into_response();
    }
    embedded(req.uri().path())
}

#[cfg(feature = "embed-web")]
fn embedded(path: &str) -> Response {
    let name = match path.trim_start_matches('/') {
        "" => "index.html",
        p => p,
    };
    match Dist::get(name) {
        Some(f) => {
            let mut res = f.data.into_owned().into_response();
            let h = res.headers_mut();
            if let Ok(v) = HeaderValue::from_str(f.metadata.mimetype()) {
                h.insert(header::CONTENT_TYPE, v);
            }
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            res
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

#[cfg(not(feature = "embed-web"))]
fn embedded(_path: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        "this voxbox-server has no web viewer built in: run it with --web-dir crates/voxbox-web/dist (after \
         `trunk build --release` there), or build it with scripts/build-server.sh",
    )
        .into_response()
}
