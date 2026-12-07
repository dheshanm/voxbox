//! `voxbox --detect`: what the terminal supports, which voxbox is asking, and what to change for full-resolution
//! images. The report is built from a [`Detection`] and an [`Env`] read once, so tests can make both up.

use std::io::IsTerminal;

use crate::term::{Choice, Detection};
use voxbox_core::render::cmap::ColorMode;

/// Where voxbox runs, as far as the environment tells.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `std::env::consts::OS` of the machine voxbox runs on (over ssh, the server, not the terminal's machine).
    pub os: String,
    pub arch: String,
    /// Running over ssh (`SSH_CONNECTION`, `SSH_CLIENT` or `SSH_TTY` set).
    pub ssh: bool,
    pub term: String,
    pub term_program: String,
    pub colorterm: String,
    /// stdin and stdout are both a terminal (otherwise the terminal can't be asked anything).
    pub tty: bool,
}

impl Env {
    pub fn current() -> Env {
        let var = |k: &str| std::env::var(k).unwrap_or_default();
        Env {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            ssh: ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"].iter().any(|k| !var(k).is_empty()),
            term: var("TERM"),
            term_program: var("TERM_PROGRAM"),
            colorterm: var("COLORTERM"),
            tty: std::io::stdin().is_terminal() && std::io::stdout().is_terminal(),
        }
    }
}

const MACOS: &str = "Ghostty, iTerm2, kitty or WezTerm";
const LINUX: &str = "Ghostty, kitty, WezTerm, foot or Konsole";
const WINDOWS: &str = "WezTerm";

/// Terminals that show voxbox's images, by the name they give in their XTVERSION answer.
fn shows_images(terminal: &str) -> bool {
    let t = terminal.to_ascii_lowercase();
    ["kitty", "ghostty", "wezterm", "iterm2", "foot", "konsole", "xterm.js"].iter().any(|n| t.starts_with(n))
}

/// What to change for full-resolution images, one line per suggestion; empty when there is nothing to change.
/// `drawing_images` says whether voxbox would draw images; `color` is the colour mode half blocks would use and
/// `color_auto` whether it was detected (not forced with `--color`).
pub fn advice(
    det: &Detection,
    choice: Choice,
    drawing_images: bool,
    color: ColorMode,
    color_auto: bool,
    env: &Env,
) -> Vec<String> {
    let mut out = Vec::new();
    if drawing_images || choice == Choice::Off {
        return out;
    }
    if !env.tty {
        out.push(
            "stdin or stdout isn't a terminal, so the terminal couldn't be asked: run voxbox --detect in it directly."
                .into(),
        );
        return out;
    }
    let apple = env.term_program == "Apple_Terminal";
    let terminal = det.terminal.as_deref().unwrap_or_default();
    if det.note.is_some() && (shows_images(terminal) || env.term_program == "vscode") {
        // a terminal that can show images but needs a setting or a protocol (VS Code, WezTerm, Konsole): the note
        // above says what to do
    } else if det.tmux && shows_images(terminal) {
        out.push(format!("{terminal} shows images, but they don't get through this tmux:"));
        out.push("  tmux 3.3 or newer passes them on (`tmux -V`); compare with `voxbox --detect` outside tmux".into());
    } else {
        if apple {
            out.push("Apple Terminal shows neither images nor 24-bit colour.".into());
        }
        out.push("For full-resolution images, use a terminal with image support:".into());
        if env.ssh {
            // the terminal is on the machine ssh was started from, which can be any of these
            out.push(format!("  macOS: {MACOS}"));
            out.push(format!("  Linux: {LINUX}"));
            out.push(format!("  Windows: {WINDOWS}"));
        } else {
            out.push(format!(
                "  {}",
                match env.os.as_str() {
                    "macos" => MACOS,
                    "windows" => WINDOWS,
                    _ => LINUX,
                }
            ));
        }
        out.push("  or VS Code's terminal with terminal.integrated.enableImages and gpuAcceleration on.".into());
        let tail = if det.tmux { ", and inside tmux 3.3 or newer" } else { "" };
        out.push(format!("  Images also work over ssh{tail}."));
    }
    if color == ColorMode::Ansi256 && color_auto && !apple {
        out.push("No 24-bit colour advertised (COLORTERM), so half blocks use the 256-colour gray ramp.".into());
        let why = if env.ssh { " (ssh doesn't pass COLORTERM on)" } else { "" };
        out.push(format!("  If the terminal has it{why}: export COLORTERM=truecolor, or voxbox --color truecolor."));
    }
    out
}

/// The whole `--detect` report. `drawing` is the protocol voxbox would draw with (`None`: half blocks).
pub fn report(
    det: &Detection,
    choice: Choice,
    drawing: Option<&str>,
    color: ColorMode,
    color_auto: bool,
    env: &Env,
) -> String {
    let mut s = String::new();
    let mut line = |k: &str, v: &str| s.push_str(&format!("{k:<14}{v}\n"));
    line("voxbox", &format!("{} ({} {})", voxbox_core::VERSION, env.os, env.arch));
    line("TERM", &env.term);
    line("TERM_PROGRAM", &env.term_program);
    line("COLORTERM", &env.colorterm);
    line("ssh", &env.ssh.to_string());
    line("tmux", &det.tmux.to_string());
    line("terminal", det.terminal.as_deref().unwrap_or("(no XTVERSION answer)"));
    line("cell size", &format!("{}×{} px", det.font.0, det.font.1));
    line("kitty zlib", &det.kitty_compression.to_string());
    let colors = match color {
        ColorMode::TrueColor => "truecolor",
        ColorMode::Ansi256 => "256 (gray ramp)",
    };
    line("colours", &format!("{colors}{}", if color_auto { "" } else { " (--color)" }));
    let draw = match (drawing, choice) {
        (Some(p), _) => format!("{p} images"),
        (None, Choice::Off) => "half-blocks (--graphics off)".into(),
        (None, _) => "half-blocks".into(),
    };
    line("would draw", &draw);
    if let Some(n) = &det.note {
        line("note", n);
    }
    let tips = advice(det, choice, drawing.is_some(), color, color_auto, env);
    if !tips.is_empty() {
        s.push('\n');
        for t in tips {
            s.push_str(&t);
            s.push('\n');
        }
    }
    s
}
