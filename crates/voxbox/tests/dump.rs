//! `--dump` and `--dump --json`: the library output and the binary (several files, errors, exit codes).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use serde_json::Value;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

/// An LAS 3D phantom and a 4D RAS series with a sidecar, like the `synth` example writes.
fn phantoms(dir: &Path) -> (PathBuf, PathBuf) {
    let t1 = Spec::new([20, 24, 22, 1], DType::I16, synth::diag([20, 24, 22], [-2.0, 2.0, 2.0]));
    let t1 = synth::write_phantom(&dir.join("t1.nii.gz"), &t1).unwrap();
    let bold = Spec::new([16, 16, 10, 5], DType::F32, synth::diag([16, 16, 10], [3.0, 3.0, 4.0]));
    let bold = synth::write_phantom(&dir.join("bold.nii"), &bold).unwrap();
    std::fs::write(dir.join("bold.json"), r#"{"RepetitionTime": 2.0, "TaskName": "rest"}"#).unwrap();
    (t1, bold)
}

fn open(p: &Path) -> Volume {
    Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap()
}

#[test]
fn json_has_the_header_orientation_and_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let (t1, bold) = phantoms(dir.path());

    let j = voxbox_core::dump::json(&open(&t1));
    assert_eq!(j["format"]["name"], "NIfTI-1");
    assert_eq!(j["datatype"]["name"], "int16");
    assert_eq!(j["shape"], serde_json::json!([20, 24, 22]));
    assert_eq!(j["orientation"]["code"], "LAS");
    assert_eq!(j["canonical"]["flip"], serde_json::json!([true, false, false]));
    assert_eq!(j["affine"]["source"], "sform");
    assert_eq!(j["volumes"], 1);
    assert_eq!(j["sidecar"], Value::Null);
    let vol0 = &j["vol0"];
    assert_eq!(vol0["display_percentiles"], serde_json::json!(["p2", "p99.5"]));
    assert_eq!(vol0["percentiles"]["p99.5"], vol0["display_range"][1]);
    assert_eq!(vol0["percentiles"].as_object().unwrap().len(), voxbox_core::dump::PCTS.len());

    let j = voxbox_core::dump::json(&open(&bold));
    assert_eq!(j["orientation"]["code"], "RAS");
    assert_eq!(j["volumes"], 5);
    assert_eq!(j["sidecar"]["fields"]["RepetitionTime"], 2.0);
    assert!(j["sidecar"]["sources"][0].as_str().unwrap().ends_with("bold.json"));
}

#[test]
fn text_dump_labels_the_display_range_it_uses() {
    let dir = tempfile::tempdir().unwrap();
    let (t1, _) = phantoms(dir.path());
    let text = voxbox_core::dump::dump(&open(&t1));
    assert!(text.contains("display range (p2–p99.5)"), "{text}");
    assert!(text.contains("orientation LAS -> RAS"));
}

fn voxbox(args: &[&str]) -> (String, String, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_voxbox")).args(args).output().unwrap();
    let s = |b: Vec<u8>| String::from_utf8(b).unwrap();
    (s(out.stdout), s(out.stderr), out.status.code().unwrap_or(-1))
}

#[test]
fn binary_dumps_several_files_as_json_lines() {
    let dir = tempfile::tempdir().unwrap();
    phantoms(dir.path());
    let d = dir.path().to_str().unwrap();

    // a directory: one compact object per line, sorted by path
    let (out, err, code) = voxbox(&["--dump", "--json", d]);
    assert_eq!((code, err.as_str()), (0, ""));
    let lines: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0]["file"].as_str().unwrap().ends_with("bold.nii"));
    assert_eq!(lines[1]["orientation"]["code"], "LAS");

    // a missing file and a glob: the rest is still dumped, the exit code says something failed
    let (out, err, code) = voxbox(&["--dump", "--json", &format!("{d}/missing.nii"), &format!("{d}/*.nii.gz")]);
    assert_eq!(code, 1);
    assert_eq!(out.lines().count(), 1);
    assert!(err.contains("missing.nii: no such file") && err.contains("1 of 2 could not be read"), "{err}");

    // text: blank line between files
    let (out, _, code) = voxbox(&["--dump", d]);
    assert_eq!(code, 0);
    assert_eq!(out.matches("\nfile ").count() + out.starts_with("file ") as usize, 2);
    assert!(out.contains("\n\nfile "));

    // --json needs --dump
    let (_, err, code) = voxbox(&["--json", d]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn binary_dump_without_files_fails() {
    let (out, err, code) = voxbox(&["--dump"]);
    assert_eq!((out.as_str(), code), ("", 1));
    assert!(err.contains("--dump needs files"), "{err}");
}

#[test]
fn gradient_tables_are_dumped() {
    let dir = tempfile::tempdir().unwrap();
    let (t1, bold) = phantoms(dir.path());
    assert_eq!(voxbox_core::dump::json(&open(&t1))["gradients"], Value::Null);
    assert!(!voxbox_core::dump::dump(&open(&bold)).contains("gradients"));
    std::fs::write(dir.path().join("bold.bval"), "5 1000 995 2000 2005").unwrap();
    std::fs::write(dir.path().join("bold.bvec"), "0 1 0 0\n0 0 1 0\n0 0 0 1\n").unwrap();
    let v = open(&bold);
    let j = voxbox_core::dump::json(&v);
    let g = &j["gradients"];
    assert_eq!(g["bvals"], serde_json::json!([5.0, 1000.0, 995.0, 2000.0, 2005.0]));
    assert_eq!(g["shells"][1], serde_json::json!({ "b": 1000, "volumes": 2 }));
    assert_eq!(g["bvecs"], Value::Null, "four directions for five volumes");
    assert_eq!(g["errors"], serde_json::json!(["bold.bvec: 4 directions for 5 volumes"]));
    assert!(g["sources"][0].as_str().unwrap().ends_with("bold.bval"));
    let text = voxbox_core::dump::dump(&v);
    assert!(text.contains("gradients   3 shells: b0×1 · 1000×2 · 2000×2\n"), "{text}");
    assert!(text.contains("error: bold.bvec: 4 directions for 5 volumes"), "{text}");
    assert!(text.contains("volumes     5\n"), "the existing lines are unchanged: {text}");
}

#[test]
fn an_mrtrix_image_dumps_its_header_and_table_but_not_its_comments() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = String::from(
        "mrtrix image\ndim: 2,2,2,2\nvox: 2,2,2,nan\nlayout: -0,+1,+2,+3\ndatatype: UInt8\n\
         transform: 1,0,0,-1\ntransform: 0,1,0,-1\ntransform: 0,0,1,-1\n\
         comments: DOE^JANE\nmrtrix_version: 3.0.4\ndw_scheme: 0,0,0,0\ndw_scheme: 1,0,0,1000\nfile: . 256\nEND\n",
    );
    while h.len() < 256 {
        h.push('\0');
    }
    let mut bytes = h.into_bytes();
    bytes.extend(0u8..16);
    let p = dir.path().join("dwi.mif");
    std::fs::write(&p, bytes).unwrap();
    let v = open(&p);
    let j = voxbox_core::dump::json(&v);
    assert_eq!(j["format"]["name"], "MRtrix");
    assert_eq!(j["volumes"], 2);
    assert_eq!(j["gradients"]["bvals"], serde_json::json!([0.0, 1000.0]));
    let fields = j["fields"].to_string();
    assert!(fields.contains("mrtrix_version") && fields.contains("2 rows"), "{fields}");
    assert!(!fields.contains("DOE"), "comments are withheld: {fields}");
    let text = voxbox_core::dump::dump(&v);
    assert!(text.contains("comments: 1 line, not shown"), "{text}");
}
