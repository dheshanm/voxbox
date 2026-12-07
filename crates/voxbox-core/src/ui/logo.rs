//! voxbox's mark: one voxel, an isometric cube, drawn in half blocks like a slice without image support. Its faces
//! are grays (lit from above, like a T1 scan's tissue) and one of its voxels, the top front one (the cursor), is vermillion (the x axis's
//! colour, `cmap::PLANE_RGB[0]`). The same pixels make `docs/logo.svg` (the README's and the web page's icon):
//! `svg()` writes it, and a test keeps the file in step with `ART`.

use image::{Rgb, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::render::cmap::{self, ColorMode};
use crate::render::gfx::{Gfx, LOGO_SLOT};
use crate::render::halfblock;

/// Pixels: the box's top, left and right faces (`T`, `L`, `R`), the lit voxel's (`A`, `B`, `C`), `.` nothing. The
/// box is two voxels a side, and the lit one is its top front corner.
#[rustfmt::skip]
pub const ART: [&str; 16] = [
    ".......TT.......",
    ".....TTTTTT.....",
    "...TTTTTTTTTT...",
    ".TTTTTTTTTTTTTT.",
    "LTTTTTTAATTTTTTR",
    "LLLTTAAAAAATTRRR",
    "LLLLBAAAAAACRRRR",
    "LLLLBBBAACCCRRRR",
    "LLLLBBBBCCCCRRRR",
    "LLLLBBBBCCCCRRRR",
    "LLLLLBBBCCCRRRRR",
    "LLLLLLLBCRRRRRRR",
    ".LLLLLLLRRRRRRR.",
    "...LLLLLRRRRR...",
    ".....LLLRRR.....",
    ".......LR.......",
];

/// Size in cells (two pixels to a cell, one above the other).
pub const W: u16 = 16;
pub const H: u16 = 8;

/// A pixel's colour, None for nothing.
fn rgb(p: u8) -> Option<[u8; 3]> {
    match p {
        b'T' => Some([208, 208, 208]),
        b'L' => Some([150, 150, 150]),
        b'R' => Some([96, 96, 96]),
        b'A' => Some(cmap::PLANE_RGB[0]),
        b'B' => Some([176, 70, 26]),
        b'C' => Some([122, 46, 16]),
        _ => None,
    }
}

/// Draw the mark at `area`'s top-left corner (clipped to `area`). With a canvas output (`gfx`, in a browser) it is a
/// picture over those cells, since a browser font's half blocks don't quite fill their cells; elsewhere half blocks.
/// Not drawn without colours (`NO_COLOR`): in the terminal's one colour it is only a hexagon, and the name beside it
/// says the same.
pub fn draw(area: Rect, buf: &mut Buffer, mode: ColorMode, gfx: Option<&Gfx>) {
    if super::theme::plain() {
        return;
    }
    let area = Rect { width: W.min(area.width), height: H.min(area.height), ..area };
    // (only the whole mark as a picture: a part of it, where the area cuts it, is drawn in half blocks)
    let whole = area.width == W && area.height == H;
    if whole && gfx.is_some_and(|g| g.picture(buf, LOGO_SLOT, area, image)) {
        return;
    }
    let (cols, rows) = (area.width as usize, area.height as usize * 2);
    let canvas: Vec<_> = ART[..rows]
        .iter()
        .flat_map(|row| row.bytes().take(cols).map(|p| rgb(p).map(|c| cmap::term_color(c, mode))))
        .collect();
    halfblock::put(&canvas, area, buf);
}

/// The mark scaled to `w`×`h` pixels (each of its pixels a block), on black: the background a canvas host's text
/// grid has where nothing set one.
pub fn image(w: u32, h: u32) -> RgbImage {
    let (aw, ah) = (ART[0].len() as u32, ART.len() as u32);
    RgbImage::from_fn(w, h, |x, y| {
        let p = ART[(y * ah / h) as usize].as_bytes()[(x * aw / w) as usize];
        Rgb(rgb(p).unwrap_or([0, 0, 0]))
    })
}

/// The mark as an SVG (one rect per run of a colour along a row), for the README and the web page's icon.
pub fn svg() -> String {
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" shape-rendering=\"crispEdges\">\n",
        ART[0].len(),
        ART.len()
    );
    for (y, row) in ART.iter().enumerate() {
        let row = row.as_bytes();
        let mut x = 0;
        while x < row.len() {
            let run = row[x..].iter().take_while(|&&p| p == row[x]).count();
            if let Some([r, g, b]) = rgb(row[x]) {
                s += &format!(
                    "  <rect x=\"{x}\" y=\"{y}\" width=\"{run}\" height=\"1\" fill=\"#{r:02x}{g:02x}{b:02x}\"/>\n"
                );
            }
            x += run;
        }
    }
    s + "</svg>\n"
}
