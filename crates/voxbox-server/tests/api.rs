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

/// A minimal DICOM image of series `uid` (one 2×2 slice).
fn dicom_file(path: &std::path::Path, uid: &str, n: u32) {
    use dicom_core::{DataElement, PrimitiveValue, Tag, VR};
    let mut o = dicom_object::InMemDicomObject::new_empty();
    let mut put = |g, e, vr, v: PrimitiveValue| o.put(DataElement::new(Tag(g, e), vr, v));
    put(0x0008, 0x0016, VR::UI, "1.2.840.10008.5.1.4.1.1.4".into());
    put(0x0008, 0x0018, VR::UI, format!("1.2.826.0.1.3680043.10.9.{n}").into());
    put(0x0020, 0x000E, VR::UI, uid.into());
    put(0x0028, 0x0010, VR::US, 2u16.into());
    put(0x0028, 0x0011, VR::US, 2u16.into());
    put(0x7FE0, 0x0010, VR::OW, vec![0u8; 8].into());
    let f = o.with_meta(dicom_object::FileMetaTableBuilder::new().transfer_syntax("1.2.840.10008.1.2.1")).unwrap();
    f.write_to_file(path).unwrap();
}

/// A flat folder of two DICOM series (and a file that isn't one): the series route names only the files of the
/// one asked about, so the viewer fetches those and not the whole folder.
#[tokio::test]
async fn a_dicom_series_among_others_in_its_folder() {
    let (t, app) = app();
    let dir = t.path().join("scans");
    std::fs::create_dir(&dir).unwrap();
    for (i, name) in ["a.1.dcm", "a.2.dcm", "a.3.dcm"].iter().enumerate() {
        dicom_file(&dir.join(name), "1.2.3.1", i as u32);
    }
    for (i, name) in ["b.1", "b.2"].iter().enumerate() {
        dicom_file(&dir.join(name), "1.2.3.2", 10 + i as u32);
    }
    std::fs::write(dir.join("notes.txt"), b"not an image").unwrap();
    let files = |uri: &str| {
        let app = app.clone();
        let uri = uri.to_string();
        async move {
            let (s, _, body) = get(&app, &uri, None).await;
            assert_eq!(s, StatusCode::OK, "{uri}");
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let mut f: Vec<String> =
                v["files"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            f.sort();
            f
        }
    };
    assert_eq!(
        files("/api/v1/series?path=/d/scans/a.2.dcm").await,
        ["/d/scans/a.1.dcm", "/d/scans/a.2.dcm", "/d/scans/a.3.dcm"]
    );
    assert_eq!(files("/api/v1/series?path=/d/scans/b.1").await, ["/d/scans/b.1", "/d/scans/b.2"]);
    // not DICOM: just itself
    assert_eq!(files("/api/v1/series?path=/d/sub-01/anat/t1.nii.gz").await, ["/d/sub-01/anat/t1.nii.gz"]);
    assert_eq!(get(&app, "/api/v1/series?path=/etc/hosts", None).await.0, StatusCode::NOT_FOUND);

    // the listing of the folder names its series (and only that folder's: not the folders above it)
    let (s, _, body) = get(&app, "/api/v1/list?path=/d/scans/a.1.dcm&ancestors=2", None).await;
    assert_eq!(s, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let dirs = v["dirs"].as_array().unwrap();
    assert_eq!(dirs[0]["path"], "/d/scans");
    let mut series: Vec<Vec<String>> = dirs[0]["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect())
        .collect();
    series.sort();
    assert_eq!(series, [vec!["a.1.dcm", "a.2.dcm", "a.3.dcm"], vec!["b.1", "b.2"]]);
    assert!(dirs[1..].iter().all(|d| d.get("series").is_none()), "{dirs:?}");
    let (_, _, body) = get(&app, "/api/v1/list?path=/d/sub-01/anat", None).await;
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(v["dirs"][0].get("series").is_none(), "no DICOM, no series");
}
