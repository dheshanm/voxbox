//! Chrome colours (xterm-256 indices, so they look the same in every terminal). Image colours are in
//! `render::cmap`.
//!
//! What each colour means, everywhere:
//! - `accent`: focus and interaction: a key that can be pressed or clicked, the focused pane or panel, the selected
//!   row, the current value of what the keys step through. Headings are plain bold, so that blue always means "this
//!   responds".
//! - `warn`: the picture is not plainly the data (radiological, bilinear, oblique, lossy, a hidden base).
//! - `crit`: something failed.
//! - `label_fg`: anatomical letters and tags drawn on the images.
//! - `SHELLS`: diffusion shells, and nothing else (kept clear of the colours above).
//!
//! voxbox's look, so new screens fit: rounded panels with plain bold titles; grays for chrome and data; half-block
//! pixels, the way the images are drawn without image support; and one vermillion voxel (`cmap::PLANE_RGB[0]`) as
//! the mark's accent (`ui::logo`, beside the text in the About box and on the welcome screen). The violet accent
//! stays for what responds, never for decoration.
//!
//! With `NO_COLOR` set (`set_plain`), chrome is drawn in the terminal's own colours: bold, reverse video and the
//! focused border's thickness carry what colour did. The images and the shells keep their colours (they are data).

use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::style::{Color, Modifier, Style};

static PLAIN: AtomicBool = AtomicBool::new(false);

/// Draw chrome without colours (`NO_COLOR`).
pub fn set_plain(on: bool) {
    PLAIN.store(on, Ordering::Relaxed);
}

/// Whether chrome is drawn without colours.
pub fn plain() -> bool {
    PLAIN.load(Ordering::Relaxed)
}

fn chrome(i: u8) -> Color {
    if plain() { Color::Reset } else { Color::Indexed(i) }
}

/// Violet: clear of the axis colours (`cmap::PLANE_RGB`), so blue only ever means the up–down axis.
pub fn accent() -> Color {
    chrome(141)
}

/// Canonical axis `n`'s colour (x, y, z: `cmap::PLANE_RGB`) in the terminal's colours. Kept with `NO_COLOR`: like
/// the shells, it links things (a line in one pane, the pane it shows), it does not decorate.
pub fn axis(n: usize, mode: crate::render::cmap::ColorMode) -> Color {
    crate::render::cmap::term_color(crate::render::cmap::PLANE_RGB[n], mode)
}

pub fn dim_fg() -> Color {
    chrome(244)
}

pub fn faint() -> Color {
    chrome(240)
}

pub fn border() -> Color {
    chrome(240)
}

/// The header and menu bars' background, always with `header_fg` text, so the bars read the same on a light terminal
/// as on a dark one.
pub fn header_bg() -> Color {
    chrome(236)
}

pub fn header_fg() -> Color {
    chrome(252)
}

pub fn warn() -> Color {
    chrome(214)
}

pub fn crit() -> Color {
    chrome(203)
}

pub fn label_fg() -> Color {
    chrome(180)
}

/// The current-volume tick on the gradients strip: a neutral bright, so that in the strip colour only ever means a
/// shell.
pub const CURRENT: Color = Color::Indexed(255);
/// Text on a filled background (a highlighted legend entry, text under the current-volume tick).
pub const ON_FILL: Color = Color::Indexed(234);
/// Diffusion shells, lowest b-value first (b0 is `dim_fg`): sky, green, yellow, peach, pale cyan, pink, none of
/// them a chrome colour (accent 141, label 180, warn 214, crit 203).
pub const SHELLS: [Color; 6] = [
    Color::Indexed(81),
    Color::Indexed(150),
    Color::Indexed(228),
    Color::Indexed(223),
    Color::Indexed(152),
    Color::Indexed(217),
];

pub fn dim() -> Style {
    Style::new().fg(dim_fg())
}

pub fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

/// A key that can be pressed (and clicked).
pub fn key() -> Style {
    Style::new().fg(accent()).add_modifier(Modifier::BOLD)
}

/// A section or panel heading: plain bold, not the accent, so it is not taken for a button.
pub fn heading() -> Style {
    bold()
}

/// The highlighted row of a menu: filled with the accent (reverse video without colours).
pub fn chosen() -> Style {
    if plain() { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new().bg(accent()).fg(Color::Black) }
}

/// The selected row of a list (picker, layers): a band behind it (reverse video without colours).
pub fn row_bg() -> Style {
    if plain() { Style::new().add_modifier(Modifier::REVERSED) } else { Style::new().bg(header_bg()) }
}
