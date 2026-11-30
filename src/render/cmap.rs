//! Intensity → terminal colour: a display window, then grayscale in truecolor or the xterm-256 gray ramp.

use ratatui::style::Color;

/// Which colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
}

impl ColorMode {
    /// Truecolor when the terminal says so (COLORTERM, or a TERM known to support it); otherwise 256 colours.
    /// Apple Terminal and many ssh sessions don't advertise truecolor, and 24-bit escapes come out garbled there.
    pub fn detect() -> ColorMode {
        let ct = std::env::var("COLORTERM").unwrap_or_default().to_lowercase();
        let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
        let prog = std::env::var("TERM_PROGRAM").unwrap_or_default();
        if ct == "truecolor" || ct == "24bit" {
            return ColorMode::TrueColor;
        }
        if prog == "Apple_Terminal" {
            return ColorMode::Ansi256;
        }
        if ["direct", "kitty", "alacritty", "wezterm", "ghostty", "foot"].iter().any(|t| term.contains(t))
            || ["iTerm.app", "WezTerm", "vscode", "ghostty"].contains(&prog.as_str())
        {
            ColorMode::TrueColor
        } else {
            ColorMode::Ansi256
        }
    }
}

/// Display window: values at or below `lo` are black, at or above `hi` white.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub lo: f32,
    pub hi: f32,
}

impl Window {
    /// 0..=1, or None for NaN (drawn as background).
    #[inline]
    pub fn norm(&self, v: f32) -> Option<f32> {
        if v.is_nan() {
            return None;
        }
        let d = self.hi - self.lo;
        Some(if d > 0.0 {
            ((v - self.lo) / d).clamp(0.0, 1.0)
        } else if v > self.lo {
            1.0
        } else {
            0.0
        })
    }
}

/// Grayscale colour for a normalised value.
#[inline]
pub fn gray(n: f32, mode: ColorMode) -> Color {
    match mode {
        ColorMode::TrueColor => {
            let g = (n * 255.0).round() as u8;
            Color::Rgb(g, g, g)
        }
        ColorMode::Ansi256 => {
            // 16 = black, 232..=255 = 24 grays, 231 = white
            let k = (n * 25.0).round() as u8;
            Color::Indexed(match k {
                0 => 16,
                25 => 231,
                k => 231 + k,
            })
        }
    }
}

/// Crosshair colour.
pub fn crosshair(mode: ColorMode) -> Color {
    match mode {
        ColorMode::TrueColor => Color::Rgb(64, 210, 120),
        ColorMode::Ansi256 => Color::Indexed(41),
    }
}
