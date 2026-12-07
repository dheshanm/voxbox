//! The half-block image widget: two vertical pixels per cell, drawn as `▀` with the upper pixel as foreground
//! and the lower as background. Works in any terminal with colour, including over ssh and inside tmux.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use super::cmap::{self, ColorMode, Colormap, Window};
use super::jump::JumpMark;
use super::layer::Overlay;
use super::raster::Raster;
use super::slice::Slice;
use super::view::Region;

/// A slice region drawn into the widget's area (`area.width` × `2 * area.height` pixels).
pub struct SliceView<'a> {
    pub slice: &'a Slice,
    /// The slice coordinates the area shows (see `render::view`).
    pub region: Region,
    pub window: Window,
    pub cmap: Colormap,
    pub mode: ColorMode,
    pub smooth: bool,
    /// Cursor in slice voxel coordinates, drawn as a crosshair (with a small gap around the cursor itself).
    pub crosshair: Option<(usize, usize)>,
    /// The crosshair's vertical and horizontal line colours (`Colormap::cross_colors`).
    pub cross_colors: [[u8; 3]; 2],
    /// On an overview: the region the zoomed view shows, outlined (the rest dimmed).
    pub overview: Option<Region>,
    /// Layers drawn over the slice.
    pub overlay: Option<Overlay<'a>>,
    /// Jump mode's grid lines or outline (its labels are text, drawn over the widget by the caller).
    pub jump: Option<JumpMark>,
}

impl SliceView<'_> {
    /// The pixels for an area of `cols`×`rows` cells; None = background.
    pub fn canvas(&self, cols: usize, rows: usize) -> Vec<Option<Color>> {
        let (cw, ch) = (cols, rows * 2);
        let mut r = Raster::new(self.slice, self.region, cw, ch, self.window, self.cmap, self.smooth);
        if let Some(o) = &self.overlay {
            r.composite(o, 1);
        }
        if let Some(b) = self.overview {
            r.overview_box(b, self.cmap.box_color(), 1);
        }
        if let Some(m) = &self.jump {
            r.jump_mark(m, self.cmap.box_color(), 1);
        }
        if let Some(c) = self.crosshair {
            r.crosshair(c, self.cross_colors, 1);
        }
        r.px.into_iter().map(|p| p.map(|c| cmap::term_color(c, self.mode))).collect()
    }
}

impl Widget for SliceView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let (cols, rows) = (area.width as usize, area.height as usize);
        if cols == 0 || rows == 0 {
            return;
        }
        put(&self.canvas(cols, rows), area, buf);
    }
}

/// Pack `area.width` × `2 * area.height` pixels into `area`, two per cell (None: the cell's half is left as it is).
pub fn put(canvas: &[Option<Color>], area: Rect, buf: &mut Buffer) {
    let (cols, rows) = (area.width as usize, area.height as usize);
    for row in 0..rows {
        for col in 0..cols {
            let top = canvas[2 * row * cols + col];
            let bot = canvas[(2 * row + 1) * cols + col];
            let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) else { continue };
            match (top, bot) {
                (None, None) => {}
                (Some(t), Some(b)) => {
                    cell.set_symbol("▀").set_fg(t).set_bg(b);
                }
                (Some(t), None) => {
                    cell.set_symbol("▀").set_fg(t).set_bg(Color::Reset);
                }
                (None, Some(b)) => {
                    cell.set_symbol("▄").set_fg(b).set_bg(Color::Reset);
                }
            }
        }
    }
}
