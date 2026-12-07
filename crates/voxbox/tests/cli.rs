//! Command-line parsing of the start-up options.

use clap::Parser;
use voxbox::cli::Args;
use voxbox_core::app::At;
use voxbox_core::render::cmap::Colormap;

fn parse(args: &[&str]) -> Result<Args, clap::Error> {
    Args::try_parse_from(std::iter::once("voxbox").chain(args.iter().copied()))
}

#[test]
fn start_up_options() {
    let a =
        parse(&["--at", "-42,-20.5,10", "--vol", "3", "--window", "-5,1200", "--cmap", "cool-warm", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Mm([-42.0, -20.5, 10.0])));
    assert_eq!(a.vol, Some(3));
    assert_eq!(a.window, Some((-5.0, 1200.0)));
    assert_eq!(a.cmap, Colormap::CoolWarm);
    assert_eq!(a.files, [std::path::PathBuf::from("f.nii")]);
    let a = parse(&["a.nii", "b.nii.gz", "--vol", "1", "c.hdr"]).unwrap();
    assert_eq!(a.files.len(), 3);
    assert!(parse(&[]).unwrap().files.is_empty(), "no files: voxbox starts in the file browser");
    assert!(parse(&["--detect"]).is_ok());

    let a = parse(&["--at=-1,2,3", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Mm([-1.0, 2.0, 3.0])));
    let a = parse(&["--at", "vox:90, 108,0", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Vox([90, 108, 0])));
    let a = parse(&["--at=vox:1,2,3", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Vox([1, 2, 3])));
    let a = parse(&["f.nii"]).unwrap();
    assert_eq!((a.at, a.vol, a.window, a.cmap), (None, None, None, Colormap::Gray));
    assert!(!a.radiological, "neurological unless asked");
    assert!(parse(&["--radiological", "f.nii"]).unwrap().radiological);
}

#[test]
fn bad_start_up_options_are_rejected() {
    for bad in [
        &["--at", "1,2", "f.nii"][..],
        &["--at", "1,2,x", "f.nii"],
        &["--at", "1,2,inf", "f.nii"],
        &["--at", "vox:1,2", "f.nii"],
        &["--at", "vox:1,2,-3", "f.nii"],
        &["--at", "vox:1,2,3.5", "f.nii"],
        &["--at", "vox:", "f.nii"],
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

#[test]
fn command_definition_is_consistent() {
    use clap::CommandFactory;
    Args::command().debug_assert();
}

#[test]
fn completions_for_every_shell() {
    use clap::ValueEnum;
    for shell in clap_complete::Shell::value_variants() {
        let mut out = Vec::new();
        voxbox::cli::completions(*shell, &mut out);
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("voxbox") && s.contains("cmap"), "{shell}");
        // value lists (elvish's and powershell's generators only complete flag names)
        if matches!(shell, clap_complete::Shell::Bash | clap_complete::Shell::Zsh | clap_complete::Shell::Fish) {
            assert!(s.contains("cool-warm"), "{shell}");
        }
    }
    let a = parse(&["--completions", "zsh"]).unwrap();
    assert_eq!(a.completions, Some(clap_complete::Shell::Zsh));
    assert!(parse(&["--completions", "zsh", "f.nii"]).is_err(), "exclusive");
    assert!(parse(&["--completions", "tcsh"]).is_err());
}

#[test]
fn man_page_has_options_keys_and_examples() {
    let mut out = Vec::new();
    voxbox::cli::man(&mut out).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains(".TH voxbox 1"), "{s}");
    for section in ["NAME", "SYNOPSIS", "OPTIONS", "KEYS", "EXAMPLES", "VERSION"] {
        assert!(s.contains(&format!(".SH {section}")), "{section}");
    }
    for needle in ["\\-\\-window", "\\-\\-completions", "next / previous file", "pick a file, or browse", "General"] {
        assert!(s.contains(needle), "{needle}");
    }
    assert!(parse(&["--man"]).unwrap().man);
    assert!(parse(&["--man", "f.nii"]).is_err());
}

#[test]
fn layer_options_in_any_order() {
    use std::path::{Path, PathBuf};
    // after or before the files: the files list does not swallow layer paths, nor the reverse
    for args in [
        &["t1.nii", "--overlay", "z.nii:lo=-2,hi=5", "--labels", "aseg.nii:outline"][..],
        &["--overlay", "z.nii:lo=-2,hi=5", "t1.nii", "--labels", "aseg.nii:outline"],
        &["--labels", "aseg.nii:outline", "--overlay=z.nii:lo=-2,hi=5", "t1.nii"],
    ] {
        let a = parse(args).unwrap();
        assert_eq!(a.files, [PathBuf::from("t1.nii")], "{args:?}");
        assert_eq!(a.overlay.len(), 1);
        assert_eq!(a.overlay[0].path, Path::new("z.nii"));
        assert_eq!(a.overlay[0].window, Some((-2.0, 5.0)));
        assert_eq!(a.labels.len(), 1);
        assert!(a.labels[0].outline);
    }
    let a = parse(&["t1.nii", "--overlay", "a.nii", "--overlay", "b.nii"]).unwrap();
    assert_eq!(a.overlay.len(), 2);
    // a path that starts with a hyphen: with `=`
    assert_eq!(parse(&["t1.nii", "--overlay=-odd.nii"]).unwrap().overlay[0].path, Path::new("-odd.nii"));
    // an option without its file is an error, not a layer named after the next option
    let e = parse(&["T1.mgz", "--overlay", "--labels", "aparc+aseg.mgz"]).unwrap_err().to_string();
    assert!(e.contains("--overlay"), "{e}");
    assert!(parse(&["T1.mgz", "--labels"]).is_err());
    // layers are for the viewer, not --dump; and typos are errors
    assert!(parse(&["--dump", "t1.nii", "--overlay", "z.nii"]).is_err());
    assert!(parse(&["t1.nii", "--overlay", "z.nii:cmap=jet"]).is_err());
    assert!(parse(&["t1.nii", "--labels", "a.nii:lo=3"]).is_err());
}
