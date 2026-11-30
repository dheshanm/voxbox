//! Command-line parsing of the start-up options.

use clap::Parser;
use voxbox::cli::Args;
use voxbox::render::cmap::Colormap;

fn parse(args: &[&str]) -> Result<Args, clap::Error> {
    Args::try_parse_from(std::iter::once("voxbox").chain(args.iter().copied()))
}

#[test]
fn start_up_options() {
    let a =
        parse(&["--at", "-42,-20.5,10", "--vol", "3", "--window", "-5,1200", "--cmap", "cool-warm", "f.nii"]).unwrap();
    assert_eq!(a.at, Some([-42.0, -20.5, 10.0]));
    assert_eq!(a.vol, Some(3));
    assert_eq!(a.window, Some((-5.0, 1200.0)));
    assert_eq!(a.cmap, Colormap::CoolWarm);
    assert_eq!(a.files, [std::path::PathBuf::from("f.nii")]);
    let a = parse(&["a.nii", "b.nii.gz", "--vol", "1", "c.hdr"]).unwrap();
    assert_eq!(a.files.len(), 3);
    assert!(parse(&[]).is_err(), "a file is required");
    assert!(parse(&["--detect"]).is_ok());

    let a = parse(&["--at=-1,2,3", "f.nii"]).unwrap();
    assert_eq!(a.at, Some([-1.0, 2.0, 3.0]));
    let a = parse(&["f.nii"]).unwrap();
    assert_eq!((a.at, a.vol, a.window, a.cmap), (None, None, None, Colormap::Gray));
}

#[test]
fn bad_start_up_options_are_rejected() {
    for bad in [
        &["--at", "1,2", "f.nii"][..],
        &["--at", "1,2,x", "f.nii"],
        &["--at", "1,2,inf", "f.nii"],
        &["--window", "5,1", "f.nii"],
        &["--window", "5,5", "f.nii"],
        &["--vol", "-1", "f.nii"],
        &["--cmap", "jet", "f.nii"],
    ] {
        assert!(parse(bad).is_err(), "{bad:?} should fail");
    }
    let e = parse(&["--window", "5,1", "f.nii"]).unwrap_err().to_string();
    assert!(e.contains("LO (5) must be less than HI (1)"), "{e}");
}
