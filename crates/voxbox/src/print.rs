//! Snapshots printed in the terminal (`--snapshot -`): through its image protocol, or as half blocks.

use std::io::Write;

use image::RgbImage;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui_image::picker::Picker;
use voxbox_core::render::cmap::{self, ColorMode};
use voxbox_core::render::halfblock;

use crate::term;

/// Draws snapshots (`--snapshot -`) in the terminal, below the shell prompt, where they stay in the scrollback.
pub struct Printer {
    /// The terminal's image protocol, if it has one (`term::detect`); otherwise half blocks.
    pub picker: Option<Picker>,
    pub mode: ColorMode,
    /// Font cell height / width (for half blocks).
    pub cell_aspect: f64,
}

impl Printer {
    /// The cells an image may take (as `print` leaves them) and their height / width, if the terminal says.
    pub fn area(&self) -> Option<((u16, u16), f64)> {
        let (cols, rows) = crossterm::terminal::size().ok()?;
        let hw = match &self.picker {
            Some(p) => {
                let f = p.font_size();
                f64::from(f.height) / f64::from(f.width.max(1))
            }
            None => self.cell_aspect,
        };
        Some(((cols.max(1), rows.saturating_sub(2).max(1)), hw))
    }

    /// Draw `img` as large as the terminal allows (keeping a line for the prompt) and move the cursor below it.
    pub fn print(&self, img: &RgbImage) -> std::io::Result<()> {
        use ratatui::backend::CrosstermBackend;
        use ratatui::{Terminal, TerminalOptions, Viewport};

        let (cols, rows) = crossterm::terminal::size()?;
        let area = Rect::new(0, 0, cols.max(1), rows.saturating_sub(2).max(1));
        let image = self.picker.as_ref().and_then(|p| term::inline(p, img, area));
        let (rect, cells) = match &image {
            Some((rect, _)) => (*rect, Vec::new()),
            None => half_blocks(img, area, self.cell_aspect, self.mode),
        };
        crossterm::terminal::enable_raw_mode()?;
        let res = (|| {
            let opts = TerminalOptions { viewport: Viewport::Inline(rect.height) };
            let mut term = Terminal::with_options(CrosstermBackend::new(std::io::stdout()), opts)?;
            let done = term.draw(|f| {
                let a = f.area();
                let r = Rect::new(a.x, a.y, rect.width.min(a.width), rect.height.min(a.height));
                match &image {
                    Some((_, p)) => f.render_widget(ratatui_image::Image::new(p), r),
                    None => halfblock::put(&cells, r, f.buffer_mut()),
                }
            })?;
            // on the image's last row: the newline below then leaves the cursor under it
            let bottom = done.area.bottom().saturating_sub(1);
            term.set_cursor_position((0, bottom))?;
            term.show_cursor()
        })();
        crossterm::terminal::disable_raw_mode()?;
        res?;
        let mut out = std::io::stdout();
        writeln!(out)?;
        out.flush()
    }
}

/// `img` resized to fit `area` as half blocks (two pixels per cell, each `cell_aspect / 2` times as tall as wide):
/// the cells it takes, at the top left of `area`, and their pixels.
fn half_blocks(img: &RgbImage, area: Rect, cell_aspect: f64, mode: ColorMode) -> (Rect, Vec<Option<Color>>) {
    let pa = cell_aspect / 2.0;
    let (iw, ih) = (img.width().max(1) as f64, img.height().max(1) as f64);
    let (cols, rows) = (area.width.max(1) as f64, area.height.max(1) as f64);
    let s = (cols / iw).min(2.0 * rows * pa / ih);
    let dw = (iw * s).round().clamp(1.0, cols) as u32;
    let dh = (ih * s / pa).round().clamp(1.0, 2.0 * rows) as u32;
    let fitted = image::imageops::resize(img, dw, dh, image::imageops::FilterType::Triangle);
    let rows = dh.div_ceil(2);
    let mut px = vec![None; dw as usize * rows as usize * 2];
    for (x, y, p) in fitted.enumerate_pixels() {
        px[y as usize * dw as usize + x as usize] = Some(cmap::term_color(p.0, mode));
    }
    (Rect::new(area.x, area.y, dw as u16, rows as u16), px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_blocks_fit_the_terminal_in_proportion() {
        // 2:1 cells make square half-block pixels: a 400×200 image in 80×20 cells is 80×40 pixels, 20 rows
        let img = RgbImage::new(400, 200);
        let (r, px) = half_blocks(&img, Rect::new(0, 0, 80, 20), 2.0, ColorMode::TrueColor);
        assert_eq!((r.width, r.height, px.len()), (80, 20, 80 * 40));
        // a tall image in a wide terminal: limited by the rows
        let img = RgbImage::new(100, 300);
        let (r, _) = half_blocks(&img, Rect::new(0, 0, 200, 30), 2.0, ColorMode::TrueColor);
        assert_eq!((r.width, r.height), (20, 30));
    }
}
