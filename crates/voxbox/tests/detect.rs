//! `voxbox --detect`: the version line and the terminal advice, for made-up terminals.

use voxbox::detect::{Env, advice, report};
use voxbox::term::{Choice, Detection};
use voxbox_core::render::cmap::ColorMode;

fn det(terminal: Option<&str>, tmux: bool, note: Option<&str>) -> Detection {
    Detection {
        protocol: None,
        font: (9, 18),
        tmux,
        kitty_compression: false,
        terminal: terminal.map(Into::into),
        note: note.map(Into::into),
    }
}

fn env(os: &str, ssh: bool, term_program: &str) -> Env {
    Env {
        os: os.into(),
        arch: "x86_64".into(),
        ssh,
        term: "xterm-256color".into(),
        term_program: term_program.into(),
        colorterm: String::new(),
        tty: true,
    }
}

fn tips(d: &Detection, color: ColorMode, e: &Env) -> String {
    advice(d, Choice::Auto, false, color, true, e).join("\n")
}

#[test]
fn report_starts_with_the_version_and_platform() {
    let r = report(&det(None, false, None), Choice::Auto, None, ColorMode::TrueColor, true, &env("linux", false, ""));
    let first = r.lines().next().unwrap();
    assert_eq!(first, format!("voxbox        {} (linux x86_64)", voxbox_core::VERSION));
    assert!(r.contains("would draw    half-blocks\n"));
    assert!(r.contains("For full-resolution images"));
}

#[test]
fn nothing_to_change_when_images_are_drawn_or_turned_off() {
    let d = det(Some("kitty(0.39.1)"), false, None);
    let e = env("linux", false, "");
    assert!(advice(&d, Choice::Auto, true, ColorMode::Ansi256, true, &e).is_empty());
    assert!(advice(&det(None, false, None), Choice::Off, false, ColorMode::Ansi256, true, &e).is_empty());
    let r = report(&d, Choice::Auto, Some("kitty"), ColorMode::TrueColor, true, &e);
    assert!(r.contains("would draw    kitty images\n"));
    assert!(r.ends_with("colours       truecolor\nwould draw    kitty images\n"), "no advice after: {r}");
}

#[test]
fn local_terminals_are_named_for_this_platform() {
    let t = tips(&det(None, false, None), ColorMode::TrueColor, &env("macos", false, ""));
    assert!(t.contains("iTerm2") && t.contains("Ghostty"), "{t}");
    assert!(!t.contains("Konsole") && !t.contains("Windows"), "{t}");
    let t = tips(&det(None, false, None), ColorMode::TrueColor, &env("linux", false, ""));
    assert!(t.contains("Konsole") && t.contains("foot") && !t.contains("iTerm2"), "{t}");
}

#[test]
fn over_ssh_every_platform_is_named() {
    // over ssh the terminal is on another machine, of unknown kind
    let t = tips(&det(None, false, None), ColorMode::Ansi256, &env("linux", true, ""));
    for want in ["macOS: ", "Linux: ", "Windows: ", "Images also work over ssh", "ssh doesn't pass COLORTERM on"] {
        assert!(t.contains(want), "missing {want:?} in {t}");
    }
}

#[test]
fn apple_terminal_is_told_why_without_the_truecolor_tip() {
    let t = tips(&det(None, false, None), ColorMode::Ansi256, &env("macos", false, "Apple_Terminal"));
    assert!(t.starts_with("Apple Terminal shows neither images nor 24-bit colour."), "{t}");
    assert!(!t.contains("COLORTERM"), "forcing truecolor garbles Apple Terminal: {t}");
}

#[test]
fn truecolor_tip_only_when_detected_256() {
    let d = det(None, false, None);
    let e = env("linux", false, "");
    assert!(tips(&d, ColorMode::Ansi256, &e).contains("export COLORTERM=truecolor"));
    assert!(!tips(&d, ColorMode::TrueColor, &e).contains("COLORTERM"));
    // --color 256 was asked for
    assert!(!advice(&d, Choice::Auto, false, ColorMode::Ansi256, false, &e).join("\n").contains("COLORTERM"));
}

#[test]
fn capable_terminal_behind_tmux_points_at_tmux() {
    let t = tips(&det(Some("WezTerm 20240203"), true, None), ColorMode::TrueColor, &env("linux", true, "tmux"));
    assert!(t.contains("WezTerm 20240203 shows images, but they don't get through this tmux"), "{t}");
    assert!(!t.contains("Ghostty"), "no other terminals suggested: {t}");
    // an outer terminal without images: other terminals, which work inside tmux too
    let t = tips(&det(Some("xterm(390)"), true, None), ColorMode::TrueColor, &env("linux", true, "tmux"));
    assert!(t.contains("Ghostty") && t.contains("inside tmux 3.3 or newer"), "{t}");
}

#[test]
fn a_note_with_the_fix_is_not_repeated() {
    let vs = "VS Code: set terminal.integrated.enableImages (and gpuAcceleration on) for full-resolution images";
    let e = env("linux", true, "");
    assert!(tips(&det(Some("xterm.js(5.6.0)"), false, Some(vs)), ColorMode::TrueColor, &e).is_empty());
    assert!(tips(&det(None, false, Some(vs)), ColorMode::TrueColor, &env("macos", false, "vscode")).is_empty());
    // a failed query on an unknown terminal still gets suggestions
    let t = tips(&det(None, false, Some("terminal query failed: timeout")), ColorMode::TrueColor, &e);
    assert!(t.contains("For full-resolution images"), "{t}");
}

#[test]
fn not_a_terminal_says_so_instead_of_suggesting_one() {
    let mut e = env("linux", false, "");
    e.tty = false;
    let t = tips(&det(None, false, Some("terminal query failed")), ColorMode::Ansi256, &e);
    assert_eq!(
        t,
        "stdin or stdout isn't a terminal, so the terminal couldn't be asked: run voxbox --detect in it directly."
    );
}
