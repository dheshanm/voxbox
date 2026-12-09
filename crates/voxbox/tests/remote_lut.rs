//! A colour table chosen from a remote folder (the browser, on `voxbox-server`): the picker asks the host to read it
//! first (`App::want_read`), and uses it once the host says it's here (`App::on_read`). And the table a labels layer
//! gets without one chosen: FreeSurfer's, for FreeSurfer label maps (`LayerSpec::table`, `App::freesurfer_lut`).
//!
//! Its own test binary: it puts files in the in-memory table (`vfs`), which the whole process shares.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::app::{App, Purpose};
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};
use voxbox_core::render::cmap::ColorMode;
use voxbox_core::render::layer::{Kind, Layer, LayerSpec, Lut, Style};
use voxbox_core::vfs;
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

const TABLE: &[u8] = b"0 Unknown 0 0 0 0\n1 Left-Thing 255 0 0 0\n";

fn open(p: &Path) -> Box<Volume> {
    Box::new(Volume::open(p, &Arc::new(AtomicU64::new(0))).unwrap())
}

/// An app showing a phantom, with one labels layer over it, its colours generated.
fn app_with_labels(dir: &Path) -> App {
    let s = Spec::new([12, 14, 13, 1], DType::I16, synth::diag([12, 14, 13], [2.0; 3]));
    let mut a = App::new("base.nii".into(), ColorMode::TrueColor, 2.0);
    a.set_volume(open(&synth::write_phantom(&dir.join("base.nii"), &s).unwrap()));
    let seg = open(&synth::write(&dir.join("seg.nii"), &s, |i, _, _, _| (i % 3) as f64).unwrap());
    a.stack.layers.push(Layer::labels(seg, Lut::default()));
    a
}

/// Type `path` into the picker and press Enter.
fn submit(a: &mut App, path: &str) {
    for c in path.chars() {
        a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    a.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

fn lut_name(a: &App, id: u32) -> Option<String> {
    let Style::Labels { lut, .. } = &a.stack.layers.list()[0].style else { panic!("labels") };
    lut.name(id).map(String::from)
}

fn note(a: &App) -> (String, bool) {
    a.files.picker.as_ref().expect("picker open").note.clone().expect("a note")
}

#[test]
fn a_remote_colour_table_is_read_before_it_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with_labels(dir.path());
    let root = Path::new("/remote-lut-test");
    vfs::set_remote(root, true);
    // a listed folder: its table is known by name and size only
    let good = root.join("tables/good.txt");
    vfs::insert_dir(root.join("tables"), true);
    vfs::insert_listed(&good, TABLE.len() as u64);
    assert!(vfs::is_lazy(&good));

    // chosen: not read here ("not read yet"), but asked of the host, the picker staying open meanwhile
    a.open_picker(Purpose::Lut(0));
    submit(&mut a, "/remote-lut-test/tables/good.txt");
    assert_eq!(a.req.read.take().as_deref(), Some(good.as_path()));
    let (text, err) = note(&a);
    assert!(!err && text.contains("reading good.txt"), "{text}");
    assert_eq!(lut_name(&a, 1), None);

    // the host has read it: used, and the picker closes
    vfs::insert(&good, TABLE.to_vec());
    a.on_read(&good, Ok(()));
    assert!(a.files.picker.is_none());
    assert_eq!(lut_name(&a, 1).as_deref(), Some("Left-Thing"));
    // (the host lets go of the bytes again; the table is kept)
    vfs::unload(&good, TABLE.len() as u64);
    assert_eq!(lut_name(&a, 1).as_deref(), Some("Left-Thing"));

    // a folder not listed yet: the table isn't known at all, so the host lists the folder and reads it
    a.open_picker(Purpose::Lut(0));
    let other = root.join("elsewhere/other.lut");
    submit(&mut a, "/remote-lut-test/elsewhere/other.lut");
    assert_eq!(a.req.read.take().as_deref(), Some(other.as_path()));
    // it wasn't there after all: the picker says why and stays
    a.on_read(&other, Err("no such file".into()));
    let (text, err) = note(&a);
    assert!(err && text.contains("other.lut: no such file"), "{text}");

    // an answer the picker no longer waits for (closed, or another table chosen since) is dropped
    submit(&mut a, "/remote-lut-test/tables/good.txt");
    a.req.read = None;
    a.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    a.open_picker(Purpose::Lut(0));
    a.on_read(&good, Err("late".into()));
    assert!(a.files.picker.as_ref().unwrap().note.is_none(), "{:?}", a.files.picker.as_ref().unwrap().note);

    vfs::remove_under(root);
}

#[test]
fn a_local_colour_table_is_used_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app_with_labels(dir.path());
    let t = dir.path().join("good.txt");
    std::fs::write(&t, TABLE).unwrap();
    a.open_picker(Purpose::Lut(0));
    submit(&mut a, &t.to_string_lossy());
    assert!(a.req.read.is_none(), "nothing for the host to read");
    assert!(a.files.picker.is_none());
    assert_eq!(lut_name(&a, 1).as_deref(), Some("Left-Thing"));
}

#[test]
fn freesurfer_label_maps_get_freesurfers_table() {
    let fs = Path::new("/fs/FreeSurferColorLUT.txt");
    let spec = |path: &str, kind| LayerSpec::new(path.into(), kind);
    for name in ["aparc+aseg.mgz", "aseg.nii.gz", "wmparc.mgz", "sub-01_synthseg.nii.gz"] {
        assert_eq!(spec(name, Kind::Labels).table(Some(fs)).as_deref(), Some(fs), "{name}");
        assert_eq!(spec(name, Kind::Auto).table(Some(fs)).as_deref(), Some(fs), "{name}");
        assert_eq!(spec(name, Kind::Labels).table(None), None, "no FreeSurfer: generated colours");
    }
    // not a FreeSurfer name, or an overlay: none
    assert_eq!(spec("seg.nii.gz", Kind::Labels).table(Some(fs)), None);
    assert_eq!(spec("aseg.mgz", Kind::Scalar).table(Some(fs)), None);
    // `lut=` wins
    let mut s = spec("aseg.mgz", Kind::Labels);
    s.lut = Some("/mine.lut".into());
    assert_eq!(s.table(Some(fs)).as_deref(), Some(Path::new("/mine.lut")));
}

#[test]
fn freesurfers_table_is_used_and_missing_it_is_no_error() {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([6, 6, 6, 1], DType::I16, synth::diag([6, 6, 6], [2.0; 3]));
    let seg = || open(&synth::write(&dir.path().join("aseg.nii"), &s, |i, _, _, _| (i % 3) as f64).unwrap());
    let table = dir.path().join("FreeSurferColorLUT.txt");
    std::fs::write(&table, TABLE).unwrap();
    let spec = LayerSpec::new(dir.path().join("aseg.nii"), Kind::Labels);
    let lut = |l: Layer| match l.style {
        Style::Labels { lut, .. } => lut,
        _ => panic!("labels"),
    };
    let l = lut(spec.build(seg(), Some(&table)).unwrap());
    assert_eq!((l.name(1), l.source.as_deref()), (Some("Left-Thing"), Some(table.as_path())));
    // FreeSurfer's table missing: generated colours, not an error
    let l = lut(spec.build(seg(), Some(&dir.path().join("nope.txt"))).unwrap());
    assert_eq!((l.name(1), l.source.as_deref()), (None, None));
    // a `lut=` missing: an error
    let mut given = spec.clone();
    given.lut = Some(dir.path().join("nope.txt"));
    assert!(given.build(seg(), Some(&table)).is_err());
}
