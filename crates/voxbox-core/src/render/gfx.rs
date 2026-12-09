//! Full-resolution slices: each pane's slice is resampled to the exact pixel size of the cells it occupies, with
//! physical (mm) proportions and the crosshair drawn at native resolution. It is then encoded once and cached until
//! the pane's content changes.
//!
//! Where the images go: in a terminal, through a graphics protocol (kitty, sixel, iTerm2) the terminal app supplies
//! (`Gfx::terminal`, a `TermOutput`), changed panes encoded in parallel; in a browser, onto canvases the host lays over
//! the text grid (`Gfx::canvas`, `Gfx::take_placed`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use image::{Rgb, RgbImage};
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Color;

use super::Plane;
use super::cmap::{Colormap, Window};
use super::jump::JumpMark;
use super::layer::{BaseStyle, Layer, Overlay};
use super::raster::Raster;
use super::slice::{self, Slice};
use super::view::Region;
use crate::vol::Volume;

/// A terminal graphics protocol (kitty, sixel, iTerm2): how a terminal host sends the painted slices. The terminal
/// app supplies one (`voxbox::term`); it is used from several threads at once, a few slices each.
pub trait TermOutput: Sync {
    /// The protocol's name, for the status line and help.
    fn name(&self) -> &'static str;
    /// A cell's size in pixels.
    fn font(&self) -> (u16, u16);
    /// `img` (exactly `size` cells' pixels) encoded to fill those cells. `in_place`: the slot already shows an image
    /// of the same size at the same place, so the new one may be drawn straight over it, without erasing first.
    fn encode(&self, img: RgbImage, size: Size, in_place: bool) -> Option<Box<dyn TermImage>>;
}

/// An image a `TermOutput` encoded.
pub trait TermImage: Send {
    /// Draw into `rect` of the frame, if the image was made for a rectangle of that size (otherwise nothing).
    fn draw(&self, rect: Rect, buf: &mut Buffer);
}

/// Everything that determines a slot's pixels; the cache key.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    plane: Plane,
    rect: Rect,
    canvas: (usize, usize),
    region: [u64; 4],
    overview: Option<[u64; 4]>,
    cursor: [usize; 3],
    t: usize,
    window: (u32, u32),
    cmap: Colormap,
    radiological: bool,
    crosshair: bool,
    plane_colors: bool,
    smooth: bool,
    jump: Option<([u64; 4], bool)>,
    /// `Layers::generation`: any change to the layers redraws.
    layers: u64,
    solo: Option<Solo>,
}

/// Where the images go.
enum Out {
    /// A terminal, through its graphics protocol.
    Term(Box<dyn TermOutput>),
    /// Canvases the host lays over the text grid (the browser): cell size in device pixels.
    Canvas(Cell<(u16, u16)>),
}

/// A slot's image, ready for its output.
enum Encoded {
    Term(Box<dyn TermImage>),
    Image(Arc<RgbImage>),
}

struct Cached {
    key: Key,
    out: Option<Encoded>,
    /// Bumped each time the slot's image is made again, so a canvas host knows when to copy it.
    version: u64,
}

/// An image the last frames drew on a canvas output (`Gfx::take_placed`): its slot, the cells it covers, the image
/// (exactly those cells' pixels), and its version (the same version, the same pixels).
pub struct Placed {
    pub slot: usize,
    pub rect: Rect,
    pub image: Arc<RgbImage>,
    pub version: u64,
}

/// What a cell under a canvas image holds until something is drawn over it: a blank in a colour nothing else uses
/// (near black, so it is invisible where the canvas doesn't cover it while the page catches up).
fn under_canvas() -> ratatui::buffer::Cell {
    let mut c = ratatui::buffer::Cell::default();
    c.set_symbol(" ").set_fg(CANVAS_MARK).set_bg(CANVAS_MARK);
    c
}

const CANVAS_MARK: Color = Color::Rgb(1, 2, 3);

/// Mark the cells a canvas image covers (`under_canvas`).
fn mark_canvas(buf: &mut Buffer, rect: Rect) {
    for y in rect.top()..rect.bottom() {
        for x in rect.left()..rect.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                *c = under_canvas();
            }
        }
    }
}

impl Placed {
    /// The parts of the image that something drawn later in the frame (a dialog, a prompt) covers, in cells
    /// relative to the image's top left; rows covered alike are merged into one rectangle. Empty: nothing covers it.
    pub fn covered(&self, buf: &Buffer) -> Vec<Rect> {
        let mark = under_canvas();
        let mut out: Vec<Rect> = Vec::new();
        // the covered runs of the rows above that are still open: (x, width, rectangle in `out`)
        let mut open: Vec<(u16, u16, usize)> = Vec::new();
        for dy in 0..self.rect.height {
            let mut runs: Vec<(u16, u16)> = Vec::new();
            let mut dx = 0;
            while dx < self.rect.width {
                let at = (self.rect.x + dx, self.rect.y + dy);
                let covered = buf.cell(at).is_some_and(|c| *c != mark);
                if covered {
                    match runs.last_mut() {
                        Some((x, w)) if *x + *w == dx => *w += 1,
                        _ => runs.push((dx, 1)),
                    }
                }
                dx += 1;
            }
            let mut next = Vec::with_capacity(runs.len());
            for (x, w) in runs {
                // the same run as in the row above: that rectangle grows a row
                let i = match open.iter().find(|o| o.0 == x && o.1 == w) {
                    Some(&(_, _, i)) => {
                        out[i].height += 1;
                        i
                    }
                    None => {
                        out.push(Rect::new(x, dy, w, 1));
                        out.len() - 1
                    }
                };
                next.push((x, w, i));
            }
            open = next;
        }
        out
    }
}

/// A picture that isn't a slice (`Gfx::picture`), as last made: for this many cells at this cell size.
struct Picture {
    cells: (u16, u16),
    font: (u16, u16),
    image: Arc<RgbImage>,
    version: u64,
}

pub struct Gfx {
    out: Out,
    cache: RefCell<Vec<Option<Cached>>>,
    /// Canvas output: pictures by slot (`Gfx::picture`).
    pictures: RefCell<HashMap<usize, Picture>>,
    /// Canvas output: what `draw` put on screen since the host last took it.
    placed: RefCell<Vec<Placed>>,
    versions: Cell<u64>,
}

/// Cache slots: each plane's main view and its overview thumbnail, then jump mode's magnifier. The lightbox's tiles
/// come after these, as many as it shows (the cache grows to hold them).
pub const SLOTS: usize = 7;

/// The slot of jump mode's magnifier (see `ui::panes`).
pub const JUMP_SLOT: usize = 6;

/// The slot of the lightbox's first tile; tile `i` is `LIGHTBOX_SLOT + i`.
pub const LIGHTBOX_SLOT: usize = SLOTS;

/// The slot of the layer strip's first thumbnail (`ui::strip`); thumbnail `i` is `STRIP_SLOT + i`. The same slots
/// as the lightbox's tiles: the strip is only drawn beside the panes, never with the lightbox.
pub const STRIP_SLOT: usize = SLOTS;

/// The slot of voxbox's mark (`ui::logo`), a picture: past any lightbox tile.
pub const LOGO_SLOT: usize = usize::MAX;

pub fn slot(plane: Plane, thumbnail: bool) -> usize {
    plane.index() * 2 + thumbnail as usize
}

/// Where a slice goes inside a pane: the cell rectangle of the image, and the image content within it (pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub rect: Rect,
    /// Canvas size in pixels (exactly `rect` × font size, so the protocol never rescales).
    pub cw: u32,
    pub ch: u32,
    /// Slice content size and offset in the canvas.
    pub dw: u32,
    pub dh: u32,
    pub ox: u32,
    pub oy: u32,
}

/// Fit a slice of `w`×`h` voxels (spacing `sx`, `sy` mm) into `area` cells of `font` pixels, keeping mm proportions.
pub fn place(area: Rect, font: (u16, u16), w: usize, h: usize, sx: f64, sy: f64) -> Option<Placement> {
    let (fw, fh) = (font.0 as f64, font.1 as f64);
    if area.width == 0 || area.height == 0 || w == 0 || h == 0 || fw <= 0.0 || fh <= 0.0 {
        return None;
    }
    let (aw, ah) = (area.width as f64 * fw, area.height as f64 * fh);
    let (wmm, hmm) = (w as f64 * sx, h as f64 * sy);
    let s = (wmm / aw).max(hmm / ah); // mm per screen pixel
    let dw = (wmm / s).round().clamp(1.0, aw);
    let dh = (hmm / s).round().clamp(1.0, ah);
    let cols = ((dw / fw).ceil() as u16).clamp(1, area.width);
    let rows = ((dh / fh).ceil() as u16).clamp(1, area.height);
    let rect = Rect::new(area.x + (area.width - cols) / 2, area.y + (area.height - rows) / 2, cols, rows);
    let (cw, ch) = (cols as u32 * font.0 as u32, rows as u32 * font.1 as u32);
    let (dw, dh) = (dw as u32, dh as u32);
    Some(Placement { rect, cw, ch, dw, dh, ox: (cw - dw) / 2, oy: (ch - dh) / 2 })
}

/// How the base slice is coloured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub window: Window,
    pub cmap: Colormap,
    pub smooth: bool,
}

/// What is drawn on top: the crosshair at `cursor` (slice voxel coordinates), the overview box and the jump grid.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Marks {
    pub cursor: Option<(usize, usize)>,
    /// The crosshair's line colours (`Colormap::cross_colors`); None: both in the colour map's crosshair colour.
    pub cross_colors: Option<[[u8; 3]; 2]>,
    pub overview: Option<Region>,
    pub jump: Option<JumpMark>,
}

/// Draw `region` of a slice into a `cw`×`ch` RGB canvas: resampled and coloured, then the overview box and the
/// crosshair at `cursor` (slice voxel coordinates). Outside the slice is black.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    s: &Slice,
    canvas: (usize, usize),
    region: Region,
    window: Window,
    cmap: Colormap,
    smooth: bool,
    cursor: Option<(usize, usize)>,
    overview: Option<Region>,
    font_w: u16,
) -> RgbImage {
    paint_with(
        s,
        canvas,
        region,
        Look { window, cmap, smooth },
        Marks { cursor, overview, ..Marks::default() },
        None,
        font_w,
    )
}

/// `paint`, with layers drawn over the slice (under the overview box and crosshair), and the jump grid: its lines
/// (or outline) under the crosshair, its labels (about a terminal cell each, from the font width) over everything.
pub fn paint_with(
    s: &Slice,
    canvas: (usize, usize),
    region: Region,
    look: Look,
    marks: Marks,
    overlay: Option<&Overlay>,
    font_w: u16,
) -> RgbImage {
    let Look { window, cmap, smooth } = look;
    let Marks { cursor, cross_colors, overview, jump } = marks;
    let (cw, ch) = canvas;
    let mut r = Raster::new(s, region, cw, ch, window, cmap, smooth);
    let th = (font_w as i64 / 8).max(1); // ~1 px at 1×, 2 px on HiDPI
    if let Some(o) = overlay {
        r.composite(o, th);
    }
    if let Some(b) = overview {
        r.overview_box(b, cmap.box_color(), (th * 2).max(2));
    }
    if let Some(m) = &jump {
        r.jump_mark(m, cmap.box_color(), th);
    }
    if let Some(c) = cursor {
        r.crosshair(c, cross_colors.unwrap_or([cmap.crosshair(); 2]), th);
    }
    if let Some(m) = jump.filter(|m| m.labels) {
        r.jump_labels(&m.grid, cmap.box_color(), [0, 0, 0], super::glyphs::label_scale(font_w));
    }
    to_image(&r)
}

/// The raster as an image; background (outside the slice) is black.
pub fn to_image(r: &Raster) -> RgbImage {
    let mut img = RgbImage::new(r.cw as u32, r.ch as u32);
    for (i, p) in r.px.iter().enumerate() {
        if let Some(c) = p {
            img.put_pixel((i % r.cw) as u32, (i / r.cw) as u32, Rgb(*c));
        }
    }
    img
}

/// One image of a stack shown on its own (a layer strip thumbnail), at full opacity whether hidden or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Solo {
    /// The base image, in its window and colour map.
    Base,
    /// `Layers::list()[i]`, over black.
    Layer(usize),
}

impl Solo {
    /// The image a layers-panel selection names (0: the base, i: `list[i - 1]`).
    pub fn of_sel(sel: usize) -> Solo {
        match sel {
            0 => Solo::Base,
            s => Solo::Layer(s - 1),
        }
    }
}

/// The overlay a view of `plane` at `cursor` draws: the whole stack (None when it is just the plain base), or with
/// `solo` one image of it alone.
#[allow(clippy::too_many_arguments)]
pub fn overlay<'a>(
    base: &'a Volume,
    layers: &'a [Layer],
    base_style: BaseStyle,
    solo: Option<Solo>,
    plane: Plane,
    cursor: [usize; 3],
    t: usize,
    radiological: bool,
    smooth: bool,
) -> Option<Overlay<'a>> {
    let (layers, base_style, solo) = match solo {
        None if layers.is_empty() && base_style.is_plain() => return None,
        None => (layers, base_style, false),
        Some(Solo::Base) => return None,
        Some(Solo::Layer(i)) => (std::slice::from_ref(layers.get(i)?), base_style, true),
    };
    Some(Overlay { base, layers, base_style, plane, cursor, t, radiological, smooth, solo })
}

/// One image to draw: where (cells), its canvas (pixels, exactly `rect` × font size), which slice region it shows,
/// and the display state.
pub struct Job<'a> {
    pub slot: usize,
    pub plane: Plane,
    pub rect: Rect,
    pub canvas: (usize, usize),
    pub region: Region,
    pub overview: Option<Region>,
    pub vol: &'a Volume,
    pub cursor: [usize; 3],
    pub t: usize,
    pub window: Window,
    pub cmap: Colormap,
    pub radiological: bool,
    pub crosshair: bool,
    /// Crosshair lines in the colours of the planes they show (`Colormap::cross_colors`).
    pub plane_colors: bool,
    pub smooth: bool,
    /// Jump mode's grid, on the view it is over.
    pub jump: Option<JumpMark>,
    /// Layers over the base, and their `Layers::generation`.
    pub layers: &'a [Layer],
    pub layers_gen: u64,
    pub base_style: BaseStyle,
    /// Show one image of the stack alone (`Solo`) instead of all of it.
    pub solo: Option<Solo>,
}

impl Gfx {
    fn with(out: Out) -> Self {
        Gfx {
            out,
            cache: RefCell::new((0..SLOTS).map(|_| None).collect()),
            pictures: RefCell::new(HashMap::new()),
            placed: RefCell::new(Vec::new()),
            versions: Cell::new(0),
        }
    }

    /// Images through a terminal graphics protocol.
    pub fn terminal(out: Box<dyn TermOutput>) -> Self {
        Self::with(Out::Term(out))
    }

    /// Images on canvases a host lays over the text grid; `font`: a cell's size in (device) pixels.
    pub fn canvas(font: (u16, u16)) -> Self {
        Self::with(Out::Canvas(Cell::new(font)))
    }

    pub fn name(&self) -> &'static str {
        match &self.out {
            Out::Term(t) => t.name(),
            Out::Canvas(_) => "canvas",
        }
    }

    pub fn font(&self) -> (u16, u16) {
        match &self.out {
            Out::Term(t) => t.font(),
            Out::Canvas(f) => f.get(),
        }
    }

    /// Whether images hide text drawn over them later in the frame. A terminal draws its images on top of the text, so
    /// a view an open menu overlaps can't use them; a canvas host cuts the covered cells out (`Placed::covered`).
    pub fn hides_text(&self) -> bool {
        match &self.out {
            Out::Term(_) => true,
            Out::Canvas(_) => false,
        }
    }

    /// A canvas output's new cell size (the page was zoomed or resized); every image is made again.
    pub fn set_font(&self, font: (u16, u16)) {
        if let Out::Canvas(f) = &self.out
            && f.replace(font) != font
        {
            self.invalidate();
        }
    }

    /// Forget all encoded images (after a full terminal clear they must be sent again anyway).
    pub fn invalidate(&self) {
        self.cache.borrow_mut().iter_mut().for_each(|c| *c = None);
    }

    /// Canvas output: the images drawn since the last call, in drawing order (later ones on top).
    pub fn take_placed(&self) -> Vec<Placed> {
        std::mem::take(&mut *self.placed.borrow_mut())
    }

    /// Canvas output: a picture that isn't a slice over the cells of `rect`. `paint` makes it for exactly those cells'
    /// pixels (width, height), and is called again only when their number or size changes. False with a terminal's
    /// output: there the caller draws it in text.
    pub fn picture(&self, buf: &mut Buffer, slot: usize, rect: Rect, paint: impl FnOnce(u32, u32) -> RgbImage) -> bool {
        let Out::Canvas(font) = &self.out else { return false };
        let font = font.get();
        if rect.is_empty() {
            return true;
        }
        let cells = (rect.width, rect.height);
        let mut pictures = self.pictures.borrow_mut();
        if !pictures.get(&slot).is_some_and(|p| p.cells == cells && p.font == font) {
            let version = self.versions.get() + 1;
            self.versions.set(version);
            let image = Arc::new(paint(u32::from(cells.0) * u32::from(font.0), u32::from(cells.1) * u32::from(font.1)));
            pictures.insert(slot, Picture { cells, font, image, version });
        }
        let p = &pictures[&slot];
        mark_canvas(buf, rect);
        self.placed.borrow_mut().push(Placed { slot, rect, image: p.image.clone(), version: p.version });
        true
    }

    fn key(j: &Job) -> Key {
        Key {
            plane: j.plane,
            rect: j.rect,
            canvas: j.canvas,
            region: j.region.bits(),
            overview: j.overview.map(|o| o.bits()),
            cursor: j.cursor,
            t: j.t,
            window: (j.window.lo.to_bits(), j.window.hi.to_bits()),
            cmap: j.cmap,
            radiological: j.radiological,
            crosshair: j.crosshair,
            plane_colors: j.plane_colors,
            smooth: j.smooth,
            jump: j.jump.map(|m| (m.grid.region.bits(), m.labels)),
            layers: j.layers_gen,
            solo: j.solo,
        }
    }

    /// Paint a job's slice at its canvas size, with its layers and marks.
    fn render(j: &Job, font_w: u16) -> RgbImage {
        let s = slice::extract(j.vol, j.plane, j.cursor, j.t, j.radiological);
        let cur = j.crosshair.then(|| j.plane.cursor_xy(j.vol.canon.dims, j.cursor, j.radiological));
        let overlay = overlay(j.vol, j.layers, j.base_style, j.solo, j.plane, j.cursor, j.t, j.radiological, j.smooth);
        let look = Look { window: j.window, cmap: j.cmap, smooth: j.smooth };
        let cross_colors = Some(j.cmap.cross_colors(j.plane, j.plane_colors));
        let marks = Marks { cursor: cur, cross_colors, overview: j.overview, jump: j.jump };
        paint_with(&s, j.canvas, j.region, look, marks, overlay.as_ref(), font_w)
    }

    /// A job's image for a terminal's protocol. `in_place`: the slot already shows an image of the same size at the
    /// same place, so the new one can be drawn straight over it (`TermOutput::encode`).
    fn encode_term(out: &dyn TermOutput, j: &Job, in_place: bool) -> Option<Encoded> {
        let img = Self::render(j, out.font().0);
        out.encode(img, Size::new(j.rect.width, j.rect.height), in_place).map(Encoded::Term)
    }

    /// Encode the images whose content changed (in a terminal in parallel, a few at a time), then draw every job's
    /// image.
    pub fn draw(&self, f: &mut Frame, jobs: &[Job]) {
        // room for every slot asked for (the lightbox's tiles)
        if let Some(top) = jobs.iter().map(|j| j.slot + 1).max() {
            let mut cache = self.cache.borrow_mut();
            if cache.len() < top {
                cache.resize_with(top, || None);
            }
        }
        // (job, in place): slots whose content changed, and whether their image keeps its size and position
        let stale: Vec<(&Job, bool)> = {
            let cache = self.cache.borrow();
            jobs.iter()
                .filter_map(|j| match &cache[j.slot] {
                    Some(c) if c.key == Self::key(j) => None,
                    Some(c) => Some((j, c.out.is_some() && c.key.rect == j.rect)),
                    None => Some((j, false)),
                })
                .collect()
        };
        if !stale.is_empty() {
            let encoded = self.encode_all(&stale);
            let mut cache = self.cache.borrow_mut();
            for (i, key, out) in encoded {
                let version = self.versions.get() + 1;
                self.versions.set(version);
                cache[i] = Some(Cached { key, out, version });
            }
        }
        let cache = self.cache.borrow();
        for j in jobs {
            let Some(Cached { out: Some(out), version, .. }) = &cache[j.slot] else { continue };
            match out {
                Encoded::Term(image) => image.draw(j.rect, f.buffer_mut()),
                Encoded::Image(image) => {
                    // the cells under the canvas: marked, so that whatever is drawn over them later in the frame (a
                    // dialog) can be told apart and cut out of the canvas (`Placed::covered`), as a terminal shows
                    // text drawn over an image's cells instead of the image
                    mark_canvas(f.buffer_mut(), j.rect);
                    self.placed.borrow_mut().push(Placed {
                        slot: j.slot,
                        rect: j.rect,
                        image: image.clone(),
                        version: *version,
                    });
                }
            }
        }
    }

    fn encode_all(&self, stale: &[(&Job, bool)]) -> Vec<(usize, Key, Option<Encoded>)> {
        let Out::Term(out) = &self.out else { return self.encode_each(stale) };
        let out: &dyn TermOutput = out.as_ref();
        // a lightbox can change dozens of tiles at once: no more threads than cores
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let per = stale.len().div_ceil(threads);
        std::thread::scope(|sc| {
            let hs: Vec<_> = stale
                .chunks(per)
                .map(|part| {
                    sc.spawn(move || {
                        part.iter()
                            .map(|&(j, in_place)| (j.slot, Self::key(j), Self::encode_term(out, j, in_place)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
        })
    }

    /// One after another, as canvas images (the browser has no threads, and copying pixels is quick).
    fn encode_each(&self, stale: &[(&Job, bool)]) -> Vec<(usize, Key, Option<Encoded>)> {
        let font_w = self.font().0;
        stale
            .iter()
            .map(|&(j, _)| (j.slot, Self::key(j), Some(Encoded::Image(Arc::new(Self::render(j, font_w))))))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_images_know_what_is_drawn_over_them() {
        let area = Rect::new(0, 0, 12, 8);
        let mut buf = Buffer::empty(area);
        let rect = Rect::new(2, 1, 8, 6);
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                buf[(x, y)] = under_canvas();
            }
        }
        let placed = Placed { slot: 0, rect, image: Arc::new(RgbImage::new(1, 1)), version: 1 };
        assert!(placed.covered(&buf).is_empty(), "nothing over it yet");
        // a dialog over its lower right corner, reaching past the image (rows 3-5, columns 6-10)
        ratatui::widgets::Widget::render(ratatui::widgets::Clear, Rect::new(6, 3, 5, 3), &mut buf);
        assert_eq!(placed.covered(&buf), vec![Rect::new(4, 2, 4, 3)], "one rectangle, relative to the image");
        // and one letter written over its top left
        buf[(2, 1)].set_symbol("x");
        assert_eq!(placed.covered(&buf), vec![Rect::new(0, 0, 1, 1), Rect::new(4, 2, 4, 3)]);
    }
}
