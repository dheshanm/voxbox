//! Sidecar discovery and BIDS inheritance.

use std::path::Path;

use serde_json::json;
use voxbox_core::vol::sidecar::{self, entities, stem};

fn write(p: &Path, v: serde_json::Value) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"").unwrap();
}

#[test]
fn names() {
    assert_eq!(stem(Path::new("/a/sub-01_task-rest_bold.nii.gz")).as_deref(), Some("sub-01_task-rest_bold"));
    assert_eq!(stem(Path::new("x/T1.NII")).as_deref(), Some("T1"));
    assert_eq!(stem(Path::new("x/scan.hdr.gz")).as_deref(), Some("scan"));
    assert_eq!(stem(Path::new("x/notes.txt")), None);
    let (e, s) = entities("sub-01_ses-2_task-rest_run-1_bold");
    assert_eq!(s, "bold");
    assert_eq!(e.len(), 4);
    assert_eq!(e[2], ("task".into(), "rest".into()));
}

#[test]
fn bids_inheritance_merges_general_to_specific() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    write(&root.join("dataset_description.json"), json!({"Name": "test", "BIDSVersion": "1.9.0"}));
    // general: applies to every rest bold
    write(&root.join("task-rest_bold.json"), json!({"TaskName": "rest", "RepetitionTime": 2.0, "SliceTiming": [0, 1]}));
    // other task / other suffix: must not apply
    write(&root.join("task-nback_bold.json"), json!({"TaskName": "nback"}));
    write(&root.join("task-rest_sbref.json"), json!({"Sbref": true}));
    // subject level overrides TR
    write(&root.join("sub-01/sub-01_task-rest_bold.json"), json!({"RepetitionTime": 0.8}));
    // the image's own sidecar
    let img = root.join("sub-01/ses-1/func/sub-01_ses-1_task-rest_run-1_bold.nii.gz");
    touch(&img);
    write(&img.with_file_name("sub-01_ses-1_task-rest_run-1_bold.json"), json!({"EchoTime": 0.03}));

    let s = sidecar::find(&img).expect("sidecar");
    assert_eq!(s.sources.len(), 3, "{:?}", s.sources);
    assert!(s.sources[0].ends_with("task-rest_bold.json"));
    assert!(s.sources[2].ends_with("sub-01_ses-1_task-rest_run-1_bold.json"));
    assert_eq!(s.fields["TaskName"], json!("rest"));
    assert_eq!(s.tr(), Some(0.8));
    assert_eq!(s.fields["EchoTime"], json!(0.03));
    assert!(!s.fields.contains_key("Sbref"));
    // where each key came from
    let origin = |k: &str| s.origin[s.fields.keys().position(|kk| kk == k).unwrap()];
    assert_eq!(origin("TaskName"), 0);
    assert_eq!(origin("RepetitionTime"), 1);
    assert_eq!(origin("EchoTime"), 2);
}

#[test]
fn without_a_dataset_root_only_the_own_directory_counts() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("bold.json"), json!({"Stray": 1}));
    let img = d.path().join("data/bold.nii");
    touch(&img);
    assert!(sidecar::find(&img).is_none());
    write(&d.path().join("data/bold.json"), json!({"RepetitionTime": 1.5}));
    let s = sidecar::find(&img).unwrap();
    assert_eq!(s.sources.len(), 1);
    assert_eq!(s.tr(), Some(1.5));
}

#[test]
fn broken_sidecars_are_reported_not_fatal() {
    let d = tempfile::tempdir().unwrap();
    let img = d.path().join("sub-01_T1w.nii.gz");
    touch(&img);
    std::fs::write(d.path().join("sub-01_T1w.json"), b"{ not json").unwrap();
    let s = sidecar::find(&img).unwrap();
    assert!(s.fields.is_empty());
    assert_eq!(s.errors.len(), 1, "{:?}", s.errors);
}

/// What opening an image reads besides the image (the browser fetches these first): its sidecars, most general
/// first, and its gradient tables.
#[test]
fn companions_are_the_sidecars_and_gradient_tables() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    write(&root.join("dataset_description.json"), json!({"Name": "test"}));
    write(&root.join("dwi.json"), json!({"a": 1}));
    let dir = root.join("sub-01/dwi");
    let img = dir.join("sub-01_dwi.nii.gz");
    touch(&img);
    write(&dir.join("sub-01_dwi.json"), json!({"b": 2}));
    touch(&dir.join("sub-01_dwi.bval"));
    // no .bvec: only files that are there
    assert_eq!(
        voxbox_core::vol::companions(&img),
        vec![root.join("dwi.json"), dir.join("sub-01_dwi.json"), dir.join("sub-01_dwi.bval")]
    );
    assert_eq!(sidecar::files(&root.join("sub-01/anat/sub-01_T1w.nii")), Vec::<std::path::PathBuf>::new());
}
