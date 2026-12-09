//! `Y`: a link to what the viewer shows, and opening one.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use voxbox_core::app::{App, At};
use voxbox_core::input::{KeyCode, KeyEvent, KeyModifiers};
use voxbox_core::link::{Link, Share};
use voxbox_core::render::cmap::{ColorMode, Colormap};
use voxbox_core::render::layer::{Kind, LayerSpec};
use voxbox_core::vol::synth::{self, Spec};
use voxbox_core::vol::{DType, Volume};

/// An app showing a 4D phantom at `path` (as the session names it).
fn app(path: &str) -> App {
    let dir = tempfile::tempdir().unwrap();
    let s = Spec::new([24, 28, 26, 5], DType::I16, synth::diag([24, 28, 26], [-6.0, 7.0, 6.5]));
    let p = synth::write_phantom(&dir.path().join("phantom.nii"), &s).unwrap();
    let mut v = Volume::open(&p, &Arc::new(AtomicU64::new(0))).unwrap();
    v.path = path.into();
    let mut a = App::new(path.into(), ColorMode::TrueColor, 2.0);
    a.files.list = vec![PathBuf::from(path)];
    a.set_volume(Box::new(v));
    a
}

fn press(a: &mut App, c: char) {
    a.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

#[test]
fn y_copies_a_link_to_this_view() {
    let mut a = app("/data/bids/sub-01/func/bold.nii.gz");
    // nowhere to link to: the command that opens it
    press(&mut a, 'Y');
    let cmd = a.req.clipboard.take().expect("a command");
    assert!(cmd.starts_with("voxbox /data/bids/sub-01/func/bold.nii.gz --at=vox:"), "{cmd}");
    assert!(cmd.ends_with(" --vol=0"), "{cmd}");
    assert!(a.panels.flash.as_ref().is_some_and(|f| !f.error && f.text == "command to open this view copied"));

    // a server with `--mount bids=/data/bids`, and a moved cursor, volume and colour map
    a.host.share = Some(Share {
        base: "https://voxbox.lab.org/".into(),
        mounts: Some(vec![(PathBuf::from("/data/bids"), "/bids".into())]),
    });
    a.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    press(&mut a, 'c');
    press(&mut a, 'Y');
    let url = a.req.clipboard.take().expect("a link");
    assert!(url.starts_with("https://voxbox.lab.org/?open=/bids/sub-01/func/bold.nii.gz&at="), "{url}");
    let link = Link::decode(url.split_once('?').unwrap().1).unwrap();
    assert_eq!(link.vol, Some(1));
    assert_eq!(link.cmap, Some(a.display.cmap));
    assert_ne!(a.display.cmap, Colormap::Gray);
    // the cursor's voxel, in the file's own indices (as the status bar shows them): opening the link goes back there
    let v = a.vol.as_ref().unwrap();
    assert_eq!(link.at, Some(At::Vox(v.canon.voxel(a.nav.cursor))));
    assert!(
        url.contains(&format!("&at=vox:{}&", v.canon.voxel(a.nav.cursor).map(|i| i.to_string()).join(","))),
        "{url}"
    );
    assert_eq!(v.canon.from_voxel(v.canon.voxel(a.nav.cursor)), a.nav.cursor);
}

#[test]
fn a_root_server_names_files_by_their_paths() {
    let share = Share { base: "https://h/".into(), mounts: Some(vec![]) };
    assert_eq!(share.source(std::path::Path::new("/data/x.nii")).as_deref(), Some("/data/x.nii"));
    let share = Share { base: "https://h/".into(), mounts: Some(vec![(PathBuf::from("/data"), "/d".into())]) };
    assert_eq!(share.source(std::path::Path::new("/data/sub/x.nii")).as_deref(), Some("/d/sub/x.nii"));
    assert_eq!(share.source(std::path::Path::new("/other/x.nii")).as_deref(), Some("/other/x.nii"));
}

#[test]
fn opening_a_link_sets_up_the_view() {
    let link =
        Link::decode("open=/d/x.nii&at=vox:1,2,3&vol=2&cmap=hot&window=0,500&labels=/d/seg.nii:outline").unwrap();
    let mut a = App::new(String::new(), ColorMode::TrueColor, 2.0);
    link.apply(&mut a);
    assert_eq!(a.start.at, Some(At::Vox([1, 2, 3])));
    assert_eq!((a.start.vol, a.start.window), (Some(2), Some((0.0, 500.0))));
    assert_eq!(a.display.cmap, Colormap::Hot);
    let mut seg = LayerSpec::new(PathBuf::from("/d/seg.nii"), Kind::Labels);
    seg.outline = true;
    assert_eq!(a.stack.want, vec![(seg, false)]);
    assert_eq!(link.open_paths(), vec![PathBuf::from("/d/x.nii")]);
}
