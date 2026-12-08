//! The server's API, as the web viewer uses it.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use tower::ServiceExt;
use voxbox_server::{Config, router, share::Fs};

/// A shared folder `d` holding `sub-01/anat/t1.nii.gz` (bytes 0..100) and its sidecar.
fn app() -> (tempfile::TempDir, axum::Router) {
    let t = tempfile::Builder::new().prefix("vbx").tempdir().unwrap();
    let anat = t.path().join("sub-01/anat");
    std::fs::create_dir_all(&anat).unwrap();
    std::fs::write(anat.join("t1.nii.gz"), (0u8..100).collect::<Vec<_>>()).unwrap();
    std::fs::write(anat.join("t1.json"), b"{}").unwrap();
    let fs = Fs::new(&[], &[("d".into(), t.path().to_path_buf())], &[], true, false).unwrap();
    let freesurfer_lut = Some("/d/FreeSurferColorLUT.txt".into());
    (t, router(Config { fs, start: None, web_dir: None, user_header: Some("x-user".into()), freesurfer_lut }))
}

async fn get(app: &axum::Router, uri: &str, range: Option<&str>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = Request::get(uri).header("x-user", "someone");
    if let Some(r) = range {
        req = req.header(header::RANGE, r);
    }
    let res = app.clone().oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (parts, body) = res.into_parts();
    (parts.status, parts.headers, body.collect().await.unwrap().to_bytes().to_vec())
}

#[tokio::test]
async fn info_names_the_mounts_and_where_to_start() {
    let (_t, app) = app();
    let (s, _, body) = get(&app, "/api/v1/info", None).await;
    assert_eq!(s, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["mounts"], serde_json::json!(["d"]));
    assert_eq!(v["start"], "/d");
    assert_eq!(v["freesurfer_lut"], "/d/FreeSurferColorLUT.txt");
}

#[tokio::test]
async fn a_file_is_listed_with_its_folder_and_those_above() {
    let (_t, app) = app();
    let (s, _, body) = get(&app, "/api/v1/list?path=/d/sub-01/anat/t1.nii.gz&ancestors=3", None).await;
    assert_eq!(s, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["file"], true);
    let paths: Vec<&str> = v["dirs"].as_array().unwrap().iter().map(|d| d["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["/d/sub-01/anat", "/d/sub-01", "/d", "/"]);
    assert_eq!(v["dirs"][0]["entries"][1], serde_json::json!({"name": "t1.nii.gz", "dir": false, "size": 100}));
    let (s, _, _) = get(&app, "/api/v1/list?path=/d/nothing", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bytes_as_stored_with_ranges() {
    let (_t, app) = app();
    let (s, h, body) = get(&app, "/api/v1/raw?path=/d/sub-01/anat/t1.nii.gz", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, (0u8..100).collect::<Vec<_>>());
    assert_eq!(h[header::CONTENT_TYPE], "application/octet-stream");
    assert!(h.get(header::CONTENT_ENCODING).is_none(), "a .gz goes as it is: the viewer decompresses it");
    let (s, _, body) = get(&app, "/api/v1/raw?path=/d/sub-01/anat/t1.nii.gz", Some("bytes=10-19")).await;
    assert_eq!(s, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body, (10u8..20).collect::<Vec<_>>());
}

#[tokio::test]
async fn nothing_outside_the_shared_folders() {
    let (_t, app) = app();
    for (uri, want) in [
        ("/api/v1/raw?path=/d/../../etc/hosts", StatusCode::BAD_REQUEST),
        ("/api/v1/raw?path=/etc/hosts", StatusCode::NOT_FOUND),
        ("/api/v1/raw?path=/d/sub-01", StatusCode::NOT_FOUND),
        ("/api/v1/raw?path=d/sub-01/anat/t1.json", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(get(&app, uri, None).await.0, want, "{uri}");
    }
}

#[tokio::test]
async fn the_viewer_or_why_it_isnt_there() {
    let (_t, app) = app();
    let (s, _, body) = get(&app, "/?open=/d/sub-01/anat/t1.nii.gz", None).await;
    if cfg!(feature = "embed-web") {
        assert_eq!(s, StatusCode::OK);
    } else {
        assert_eq!(s, StatusCode::NOT_FOUND);
        assert!(String::from_utf8_lossy(&body).contains("--web-dir"));
    }
}
