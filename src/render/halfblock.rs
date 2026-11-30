//! The half-block image widget: two vertical pixels per cell, drawn as `▀` with the upper pixel as foreground
//! and the lower as background. Works in any terminal with colour, including over ssh and inside tmux.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::Widget;

use super::cmap::{self, ColorMode, Colormap, Window};
use super::fit::Fit;
use super::slice::Slice;

pub struct SliceView<'a> {
    pub slice: &'a Slice,
    pub fit: Fit,
    pub window: Window,
    pub cmap: Colormap,
    pub mode: ColorMode,
    /// Cursor in slice voxel coordinates, drawn as a crosshair (with a small gap around the cursor itself).
    pub crosshair: Option<(usize, usize)>,
}

impl SliceView<'_> {
    /// The pixel canvas (`fit.cw` × `fit.ch`); None = background.
    pub fn canvas(&self) -> Vec<Option<Color>> {
        let f = &self.fit;
        let mut c = vec![None; f.cw * f.ch];
        let s = self.slice;
        for y in 0..f.dh {
            for x in 0..f.dw {
                let ((x0, x1), (y0, y1)) = f.footprint(x, y, s.w, s.h);
                let (mut sum, mut n) = (0.0f64, 0u32);
                for yy in y0..y1 {
                    for &v in &s.px[yy * s.w + x0..yy * s.w + x1] {
                        if v.is_finite() {
                            sum += v as f64;
                            n += 1;
                        }
                    }
                }
                let v = if n == 0 { f32::NAN } else { (sum / n as f64) as f32 };
                c[(f.oy + y) * f.cw + f.ox + x] =
                    Some(self.window.norm(v).map_or(Color::Black, |n| cmap::color(n, self.cmap, self.mode)));
            }
        }
        if let Some((cx, cy)) = self.crosshair {
            let (px, py) = f.dst(cx, cy);
            let col = Some(cmap::term_color(self.cmap.crosshair(), self.mode));
            let gap = 1;
            for y in 0..f.dh {
                if y.abs_diff(py) > gap {
                    c[(f.oy + y) * f.cw + f.ox + px] = col;
                }
            }
            for x in 0..f.dw {
                if x.abs_diff(px) > gap {
                    c[(f.oy + py) * f.cw + f.ox + x] = col;
                }
            }
        }
        c
    }
}

impl Widget for SliceView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let f = self.fit;
        if f.dw == 0 || f.dh == 0 {
            return;
        }
        let canvas = self.canvas();
        for row in 0..(f.ch / 2).min(area.height as usize) {
            for col in 0..f.cw.min(area.width as usize) {
                let top = canvas[2 * row * f.cw + col];
                let bot = canvas[(2 * row + 1) * f.cw + col];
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
}
