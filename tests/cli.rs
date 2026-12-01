//! Command-line parsing of the start-up options.

use clap::Parser;
use voxbox::app::At;
use voxbox::cli::Args;
use voxbox::render::cmap::Colormap;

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
    assert!(parse(&[]).is_err(), "a file is required");
    assert!(parse(&["--detect"]).is_ok());

    let a = parse(&["--at=-1,2,3", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Mm([-1.0, 2.0, 3.0])));
    let a = parse(&["--at", "vox:90, 108,0", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Vox([90, 108, 0])));
    let a = parse(&["--at=vox:1,2,3", "f.nii"]).unwrap();
    assert_eq!(a.at, Some(At::Vox([1, 2, 3])));
    let a = parse(&["f.nii"]).unwrap();
    assert_eq!((a.at, a.vol, a.window, a.cmap), (None, None, None, Colormap::Gray));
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
    for needle in ["\\-\\-window", "\\-\\-completions", "next / previous file", "pick a file, dir or glob", "General"] {
        assert!(s.contains(needle), "{needle}");
    }
    assert!(parse(&["--man"]).unwrap().man);
    assert!(parse(&["--man", "f.nii"]).is_err());
}
