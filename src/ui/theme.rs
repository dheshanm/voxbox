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

pub fn dim() -> Style {
    Style::new().fg(DIM)
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

pub fn key() -> Style {
    Style::new().fg(ACCENT).add_modifier(Modifier::BOLD)
}
