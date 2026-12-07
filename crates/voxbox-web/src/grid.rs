//! The text grid's backend: Ratzilla's WebGL2 backend, with full blocks drawn as cell backgrounds.
//!
//! A terminal draws block elements itself, filling the whole cell, so the UI's bars (the gradients strip, the
//! colorbar, the window histogram, the layer swatches) are solid. The WebGL2 backend takes every glyph from the
//! browser's font instead, and a font's `█` doesn't fill the grid's cell exactly: each column of a bar shows a seam.
//! A cell's background always fills it, so a `█` is handed over as a blank cell in the block's colour, and so is a
//! half block whose two halves are one colour (the inside of a half-block picture, such as the About box's mark).

use std::ops::{Deref, DerefMut};

use ratzilla::WebGl2Backend;
use ratzilla::ratatui::backend::{Backend, ClearType, WindowSize};
use ratzilla::ratatui::buffer::Cell;
use ratzilla::ratatui::layout::{Position, Size};
use ratzilla::ratatui::style::{Color, Modifier};

/// The backend's colours for `Color::Reset`: white text on black.
const DEFAULT_FG: Color = Color::Rgb(255, 255, 255);
const DEFAULT_BG: Color = Color::Rgb(0, 0, 0);

pub struct Grid(pub WebGl2Backend);

impl Deref for Grid {
    type Target = WebGl2Backend;
    fn deref(&self) -> &WebGl2Backend {
        &self.0
    }
}

impl DerefMut for Grid {
    fn deref_mut(&mut self) -> &mut WebGl2Backend {
        &mut self.0
    }
}

/// The cell as drawn: a full block becomes a blank in the colour the block would have been drawn in, and so does a
/// half block in one colour (its halves can't be told apart, and the font's glyph may leave a seam between them).
fn solid(cell: &Cell) -> Cell {
    let mut c = cell.clone();
    let half = matches!(cell.symbol(), "▀" | "▄") && cell.fg == cell.bg && cell.fg != Color::Reset;
    if cell.symbol() != "█" && !half {
        return c;
    }
    let ink = if half {
        cell.fg
    } else if cell.modifier.contains(Modifier::REVERSED) {
        if cell.bg == Color::Reset { DEFAULT_BG } else { cell.bg }
    } else if cell.fg == Color::Reset {
        DEFAULT_FG
    } else {
        cell.fg
    };
    c.set_symbol(" ");
    c.bg = ink;
    c.modifier = Modifier::empty();
    c
}

impl Backend for Grid {
    type Error = <WebGl2Backend as Backend>::Error;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let cells: Vec<(u16, u16, Cell)> = content.map(|(x, y, c)| (x, y, solid(c))).collect();
        self.0.draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.hide_cursor()
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.show_cursor()
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        self.0.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        self.0.set_cursor_position(position)
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        self.0.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Self::Error> {
        self.0.clear_region(clear_type)
    }

    fn size(&self) -> Result<Size, Self::Error> {
        self.0.size()
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.0.window_size()
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}
