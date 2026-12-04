//! Chrome colours (xterm-256 indices, so they look the same in every terminal). Image colours are in
//! `render::cmap`.

use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Indexed(110);
pub const DIM: Color = Color::Indexed(244);
pub const FAINT: Color = Color::Indexed(240);
pub const BORDER: Color = Color::Indexed(240);
pub const HEADER_BG: Color = Color::Indexed(236);
pub const WARN: Color = Color::Indexed(214);
pub const CRIT: Color = Color::Indexed(203);
pub const LABEL: Color = Color::Indexed(180);
/// The current-volume tick on the gradients strip: a neutral bright, so that in the strip colour only ever means a
/// shell.
pub const CURRENT: Color = Color::Indexed(255);
/// Text on a filled background (a highlighted legend entry, text under the current-volume tick).
pub const ON_FILL: Color = Color::Indexed(234);
/// Diffusion shells, lowest b-value first (b0 is `DIM`).
pub const SHELLS: [Color; 6] = [
    Color::Indexed(110),
    Color::Indexed(150),
    Color::Indexed(180),
    Color::Indexed(209),
    Color::Indexed(176),
    Color::Indexed(80),
];

pub fn dim() -> Style {
    Style::new().fg(DIM)
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

pub fn key() -> Style {
    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
}
