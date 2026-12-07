//! Expanding command-line / picker arguments: files, directories and globs.

use std::fs;
use std::path::{Path, PathBuf};

use voxbox_core::files::{expand, expand_all};

fn touch(root: &Path, rel: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"").unwrap();
}

fn rel(root: &Path, v: &[PathBuf]) -> Vec<String> {
    v.iter().map(|p| p.strip_prefix(root).unwrap().to_string_lossy().into_owned()).collect()
}

fn dataset() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for f in [
        "sub-01/anat/sub-01_T1w.nii.gz",
        "sub-01/anat/sub-01_T1w.json",
        "sub-01/func/sub-01_task-rest_bold.nii",
        "sub-02/anat/sub-02_T1w.NII.GZ",
        "legacy/scan.hdr",
        "legacy/scan.img",
        ".git/x.nii",
        "sub-02/.hidden.nii",
        "notes.txt",
    ] {
        touch(d.path(), f);
    }
    fs::create_dir_all(d.path().join("empty")).unwrap();
    d
}

#[test]
fn directories_are_searched_recursively_for_images() {
    let d = dataset();
    let r = d.path();
    let got = expand(r.to_str().unwrap()).unwrap();
    assert_eq!(
        rel(r, &got),
        [
            "legacy/scan.hdr",
            "sub-01/anat/sub-01_T1w.nii.gz",
            "sub-01/func/sub-01_task-rest_bold.nii",
            "sub-02/anat/sub-02_T1w.NII.GZ",
        ],
        "sorted; no .img halves, sidecars, other files or hidden entries"
    );
    let e = expand(r.join("empty").to_str().unwrap()).unwrap_err();
    assert!(e.contains("no NIfTI files in this directory"), "{e}");
}

#[test]
fn globs_keep_images_and_search_matched_directories() {
    let d = dataset();
    let r = d.path();
    let g = |pat: &str| expand(&format!("{}/{pat}", r.display())).map(|v| rel(r, &v));
    assert_eq!(g("sub-*/anat/*T1w*").unwrap(), ["sub-01/anat/sub-01_T1w.nii.gz", "sub-02/anat/sub-02_T1w.NII.GZ"]);
    assert_eq!(g("**/*bold.nii").unwrap(), ["sub-01/func/sub-01_task-rest_bold.nii"]);
    assert_eq!(g("sub-0[1]").unwrap(), ["sub-01/anat/sub-01_T1w.nii.gz", "sub-01/func/sub-01_task-rest_bold.nii"]);
    assert!(g("*.xyz").unwrap_err().contains("no NIfTI files match"));
}

#[test]
fn files_missing_paths_and_duplicates() {
    let d = dataset();
    let r = d.path();
    // a file named directly is opened whatever its name
    assert_eq!(rel(r, &expand(r.join("legacy/scan.img").to_str().unwrap()).unwrap()), ["legacy/scan.img"]);
    assert!(expand(r.join("nope.nii").to_str().unwrap()).unwrap_err().contains("no such file"));
    assert!(expand("  ").is_err());
    let t1 = r.join("sub-01/anat/sub-01_T1w.nii.gz").display().to_string();
    let (files, errors) = expand_all(&[t1.clone(), format!("{}/sub-01", r.display()), "missing.nii".into()]);
    assert_eq!(rel(r, &files), ["sub-01/anat/sub-01_T1w.nii.gz", "sub-01/func/sub-01_task-rest_bold.nii"]);
    assert_eq!(errors, ["missing.nii: no such file"]);
}
