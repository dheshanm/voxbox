//! Full-resolution slices through a terminal graphics protocol (kitty, sixel, iTerm2) via ratatui-image.
//!
//! Each pane's slice is resampled to the exact pixel size of the cells it occupies, with physical (mm) proportions
//! and the crosshair drawn at native resolution. It is then encoded once and cached until the pane's content
//! changes; panes that changed are encoded in parallel.

use std::cell::RefCell;

use image::{DynamicImage, Rgb, RgbImage};
use ratatui::Frame;
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::cap_parser::QueryStdioOptions;
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::protocol::iterm2::Iterm2;
use ratatui_image::{Image, Resize};

use super::Plane;
use super::cmap::{Colormap, Window};
use super::jump::JumpMark;
use super::layer::{BaseStyle, Layer, Overlay};
use super::raster::Raster;
use super::slice::{self, Slice};
use super::view::Region;
use crate::vol::Volume;

/// Which protocol to use (`--graphics`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Auto,
    Kitty,
    Sixel,
    Iterm2,
    Off,
}

/// What detection found, for `--detect` and the help screen.
#[derive(Debug, Clone)]
pub struct Detection {
    pub protocol: Option<ProtocolType>,
    pub font: (u16, u16),
    pub tmux: bool,
    /// The terminal accepts zlib-compressed kitty images (`o=z`), so kitty slices go out compressed.
    pub kitty_compression: bool,
    /// The terminal's own name and version (its XTVERSION answer), e.g. `kitty(0.39.1)` or `xterm.js(5.6.0)`.
    pub terminal: Option<String>,
    pub note: Option<String>,
}

pub fn protocol_name(p: ProtocolType) -> &'static str {
    match p {
        ProtocolType::Kitty => "kitty",
        ProtocolType::Sixel => "sixel",
        ProtocolType::Iterm2 => "iTerm2",
        ProtocolType::Halfblocks => "half-blocks",
    }
}

/// What to ask the terminal. Kitty compression matters a lot: a slice is sent as RGBA, and with three panes that is
/// several MB per step uncompressed (much worse through tmux, which relays every byte). Grayscale slices with a
/// constant alpha deflate many-fold. Terminals that don't confirm support keep getting uncompressed images.
fn query_options() -> QueryStdioOptions {
    QueryStdioOptions { kitty_compression: true, ..Default::default() }
}

/// Query the terminal (must run before the input thread starts reading stdin) and decide on a protocol.
pub fn detect(choice: Choice) -> (Option<Gfx>, Detection) {
    let none = |note: Option<String>| {
        (None, Detection { protocol: None, font: (0, 0), tmux: false, kitty_compression: false, terminal: None, note })
    };
    if choice == Choice::Off {
        return none(None);
    }
    let mut picker = match settled(|| Picker::from_query_stdio_with_options(query_options())) {
        Ok(p) => p,
        Err(e) => return none(Some(format!("terminal query failed: {e}"))),
    };
    let fs = picker.font_size();
    let caps = picker.capabilities().clone();
    if let Some(why) = unanswered(&caps) {
        return none(Some(why.into()));
    }
    let terminal = terminal_name(picker.tmux_detected());
    // VS Code's terminal is xterm.js. TERM_PROGRAM only says so when VS Code is the direct parent: inside tmux it
    // is "tmux", and over ssh it is unset. XTVERSION gets through both.
    let vscode = std::env::var("TERM_PROGRAM").is_ok_and(|t| t == "vscode")
        || terminal.as_deref().is_some_and(|t| t.starts_with("xterm.js"));
    let mut note = None;
    let proto = match choice {
        Choice::Kitty => Some(ProtocolType::Kitty),
        Choice::Sixel => Some(ProtocolType::Sixel),
        Choice::Iterm2 => Some(ProtocolType::Iterm2),
        Choice::Off => None,
        Choice::Auto if vscode => {
            // VS Code advertises iTerm2 via TERM_PROGRAM even when its image support is switched off; only its
            // sixel answer to the capability query proves images will actually show.
            if caps.contains(&Capability::Sixel) {
                Some(ProtocolType::Iterm2)
            } else {
                note = Some(
                    "VS Code: set terminal.integrated.enableImages (and gpuAcceleration on) for full-resolution images"
                        .into(),
                );
                None
            }
        }
        Choice::Auto => match picker.protocol_type() {
            ProtocolType::Halfblocks => None,
            // ratatui-image draws kitty images through Unicode placeholders, and a kitty "OK" doesn't promise those
            ProtocolType::Kitty if terminal.as_deref().is_some_and(|t| !kitty_placeholders(t)) => {
                if caps.contains(&Capability::Sixel) {
                    Some(ProtocolType::Sixel)
                } else {
                    note = Some(format!(
                        "{}: kitty images without Unicode placeholders; try --graphics sixel or iterm2",
                        terminal.as_deref().unwrap_or_default()
                    ));
                    None
                }
            }
            p => Some(p),
        },
    };
    let det = Detection {
        protocol: proto,
        font: (fs.width, fs.height),
        tmux: picker.tmux_detected(),
        kitty_compression: caps.contains(&Capability::KittyCompression),
        terminal,
        note,
    };
    match proto {
        Some(p) => {
            picker.set_protocol_type(p);
            (Some(Gfx::new(picker)), det)
        }
        None => (None, det),
    }
}

/// Why the terminal's answer to the query is no good for images, if it isn't: it must report its cell size in pixels.
///
/// Without that, ratatui-image (12 and later) still returns a half-blocks picker, with a cell size from the ioctl or
/// a made-up 10×20, and then capabilities only hold what the terminal did answer (nothing, if it didn't). Images
/// sized from a guess would not fit their cells, so no protocol is used, not even a forced one.
fn unanswered(caps: &[Capability]) -> Option<&'static str> {
    if caps.iter().any(|c| matches!(c, Capability::CellSize(Some(_)))) {
        None
    } else if caps.is_empty() {
        Some("terminal did not answer the graphics query")
    } else {
        Some("terminal did not report its cell size in pixels")
    }
}

/// Run ratatui-image's terminal query and leave the terminal's settings as they were.
///
/// The query turns off echo and line editing while it waits for the answer, but if the terminal doesn't answer in
/// time it returns without turning them back on. In the viewer the terminal is already raw, so that is harmless.
/// Outside it (`--detect`, `--snapshot -`) the next raw-mode switch (ours, for XTVERSION) would record the changed
/// settings as the terminal's own and "restore" them at exit, leaving the shell without echo or line input. So:
/// put them back ourselves.
#[cfg(unix)]
fn settled<T>(query: impl FnOnce() -> T) -> T {
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};

    let stdin = std::io::stdin();
    let raw = crossterm::terminal::is_raw_mode_enabled().unwrap_or(true);
    let before = if raw { None } else { tcgetattr(&stdin).ok() };
    let r = query();
    if let Some(before) = before
        && let Err(e) = tcsetattr(&stdin, OptionalActions::Now, &before)
    {
        tracing::warn!("could not restore the terminal settings: {e}");
    }
    r
}

#[cfg(not(unix))]
fn settled<T>(query: impl FnOnce() -> T) -> T {
    query()
}

/// Terminals whose kitty graphics include Unicode placeholders (`U=1`), which ratatui-image's kitty mode relies on.
/// Others (xterm.js, WezTerm, Konsole, ...) answer the kitty query "OK" but then show the placeholder characters as
/// boxes.
fn kitty_placeholders(terminal: &str) -> bool {
    let t = terminal.to_ascii_lowercase();
    t.starts_with("kitty") || t.starts_with("ghostty")
}

/// The terminal's XTVERSION answer, if it gives one. Inside tmux, tmux has already asked the outer terminal and keeps
/// the answer as `client_termtype`; asking ourselves would only reach tmux.
fn terminal_name(tmux: bool) -> Option<String> {
    let name = if tmux {
        let out = std::process::Command::new("tmux").args(["display-message", "-p", "#{client_termtype}"]).output();
        out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        query_xtversion()
    }?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// Ask for XTVERSION (`CSI > 0 q`), followed by a status report (`CSI 5 n`) that every terminal answers, so a
/// terminal that ignores the first doesn't leave us waiting.
#[cfg(unix)]
fn query_xtversion() -> Option<String> {
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    use crossterm::terminal::{disable_raw_mode, enable_raw_mode, is_raw_mode_enabled};
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let was_raw = is_raw_mode_enabled().ok()?;
    if !was_raw {
        enable_raw_mode().ok()?;
    }
    let answer = (|| {
        let mut out = std::io::stdout();
        out.write_all(b"\x1b[>0q\x1b[5n").ok()?;
        out.flush().ok()?;
        let stdin = std::io::stdin();
        let fd = stdin.as_fd();
        let deadline = Instant::now() + Duration::from_millis(1000);
        let mut buf = Vec::new();
        while !buf.ends_with(b"\x1b[0n") {
            let left = deadline.checked_duration_since(Instant::now())?;
            let ts = Timespec::try_from(left).ok()?;
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            if poll(&mut fds, Some(&ts)).ok()? == 0 {
                return None;
            }
            // straight from the fd: std's buffered stdin would hold on to bytes that poll can no longer see
            let mut chunk = [0u8; 64];
            match rustix::io::read(fd, &mut chunk) {
                Ok(0) | Err(_) => return None,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        parse_xtversion(&buf)
    })();
    if !was_raw {
        let _ = disable_raw_mode();
    }
    answer
}

#[cfg(not(unix))]
fn query_xtversion() -> Option<String> {
    None
}

/// The name in an XTVERSION answer, `ESC P > | name ESC \`.
fn parse_xtversion(buf: &[u8]) -> Option<String> {
    let start = buf.windows(3).position(|w| w == b"\x1bP>")? + 3;
    let rest = &buf[start..];
    let rest = rest.strip_prefix(b"|").unwrap_or(rest);
    let end = rest.windows(2).position(|w| w == b"\x1b\\")?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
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
}

struct Cached {
    key: Key,
    proto: Option<Protocol>,
}

/// Cache slots: each plane's main view and its overview thumbnail, then jump mode's magnifier. The lightbox's tiles
/// come after these, as many as it shows (the cache grows to hold them).
pub const SLOTS: usize = 7;

/// The slot of jump mode's magnifier (see `ui::panes`).
pub const JUMP_SLOT: usize = 6;

/// The slot of the lightbox's first tile; tile `i` is `LIGHTBOX_SLOT + i`.
pub const LIGHTBOX_SLOT: usize = SLOTS;

pub fn slot(plane: Plane, thumbnail: bool) -> usize {
    plane.index() * 2 + thumbnail as usize
}

pub struct Gfx {
    picker: Picker,
    cache: RefCell<Vec<Option<Cached>>>,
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

/// Encode `img` to fill `size` cells: iTerm2 images sized in cells, others through ratatui-image. `in_place`: drawn
/// over an image of the same size and place, so the erase prefix is dropped (see `without_erase`).
fn protocol(picker: &Picker, img: RgbImage, size: Size, in_place: bool) -> Option<Protocol> {
    let proto = if picker.protocol_type() == ProtocolType::Iterm2 {
        iterm2_in_cells(&img, size, picker.tmux_detected(), !in_place)
    } else {
        picker
            .new_protocol(DynamicImage::ImageRgb8(img), size, Resize::Fit(None))
            .map(|p| if in_place { without_erase(p) } else { p })
            .map_err(|e| e.to_string())
    };
    proto.inspect_err(|e| tracing::warn!("image encoding failed: {e}")).ok()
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
}

impl Gfx {
    pub fn new(picker: Picker) -> Self {
        Gfx { picker, cache: RefCell::new((0..SLOTS).map(|_| None).collect()) }
    }

    pub fn name(&self) -> &'static str {
        protocol_name(self.picker.protocol_type())
    }

    pub fn font(&self) -> (u16, u16) {
        let f = self.picker.font_size();
        (f.width, f.height)
    }

    /// Forget all encoded images (after a full terminal clear they must be sent again anyway).
    pub fn invalidate(&self) {
        self.cache.borrow_mut().iter_mut().for_each(|c| *c = None);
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
        }
    }

    /// `in_place`: the slot already shows an image of the same size at the same place, so the new one can be drawn
    /// straight over it (see `without_erase`).
    fn encode(picker: &Picker, j: &Job, in_place: bool) -> Option<Protocol> {
        let fs = picker.font_size();
        let s = slice::extract(j.vol, j.plane, j.cursor, j.t, j.radiological);
        let cur = j.crosshair.then(|| j.plane.cursor_xy(j.vol.canon.dims, j.cursor, j.radiological));
        let overlay = (!j.layers.is_empty() || !j.base_style.is_plain()).then_some(Overlay {
            base: j.vol,
            layers: j.layers,
            base_style: j.base_style,
            plane: j.plane,
            cursor: j.cursor,
            t: j.t,
            radiological: j.radiological,
            smooth: j.smooth,
        });
        let look = Look { window: j.window, cmap: j.cmap, smooth: j.smooth };
        let cross_colors = Some(j.cmap.cross_colors(j.plane, j.plane_colors));
        let marks = Marks { cursor: cur, cross_colors, overview: j.overview, jump: j.jump };
        let img = paint_with(&s, j.canvas, j.region, look, marks, overlay.as_ref(), fs.width);
        protocol(picker, img, Size::new(j.rect.width, j.rect.height), in_place)
    }

    /// A finished image (a snapshot) as large as fits in `area`, keeping its proportions: the cells it takes, at the
    /// top left of `area`, and the encoded image for them.
    pub fn inline(&self, img: &RgbImage, area: Rect) -> Option<(Rect, Protocol)> {
        let font = self.font();
        let p = place(area, font, img.width() as usize, img.height() as usize, 1.0, 1.0)?;
        let fitted = if (p.dw, p.dh) == img.dimensions() {
            img.clone()
        } else {
            image::imageops::resize(img, p.dw, p.dh, image::imageops::FilterType::Triangle)
        };
        // the canvas is exactly the cells' pixels, so no protocol rescales it; the image sits at its top left
        let mut canvas = RgbImage::new(p.cw, p.ch);
        image::imageops::replace(&mut canvas, &fitted, 0, 0);
        let rect = Rect::new(area.x, area.y, p.rect.width, p.rect.height);
        protocol(&self.picker, canvas, Size::new(rect.width, rect.height), false).map(|pr| (rect, pr))
    }

    /// Encode the images whose content changed (in parallel, a few at a time), then draw every job's image.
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
                    Some(c) => Some((j, c.proto.is_some() && c.key.rect == j.rect)),
                    None => Some((j, false)),
                })
                .collect()
        };
        if !stale.is_empty() {
            let picker = &self.picker;
            // a lightbox can change dozens of tiles at once: no more threads than cores
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
            let per = stale.len().div_ceil(threads);
            let encoded: Vec<(usize, Key, Option<Protocol>)> = std::thread::scope(|sc| {
                let hs: Vec<_> = stale
                    .chunks(per)
                    .map(|part| {
                        sc.spawn(move || {
                            part.iter()
                                .map(|&(j, in_place)| (j.slot, Self::key(j), Self::encode(picker, j, in_place)))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                hs.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
            });
            let mut cache = self.cache.borrow_mut();
            for (i, key, proto) in encoded {
                cache[i] = Some(Cached { key, proto });
            }
        }
        let cache = self.cache.borrow();
        for j in jobs {
            if let Some(Cached { proto: Some(proto), .. }) = &cache[j.slot]
                && proto.size() == Size::new(j.rect.width, j.rect.height)
            {
                f.render_widget(Image::new(proto), j.rect);
            }
        }
    }
}

/// The sequence ratatui-image puts before iTerm2 and sixel images to erase their area: blank `w` cells, move down,
/// for each of `h` rows, then move back up.
fn erase_seq(esc: &str, size: Size) -> String {
    if size.height == 1 {
        format!("{esc}[{}X", size.width)
    } else {
        let mut s = format!("{esc}[{}X{esc}[1B", size.width).repeat(size.height as usize);
        s.push_str(&format!("{esc}[{}A", size.height));
        s
    }
}

/// An iTerm2 inline image sized in **cells** (`width=cols;height=rows;preserveAspectRatio=0`), not pixels.
///
/// ratatui-image gives iTerm2 images a pixel size, computed from the cell size measured at startup. If the font size
/// changes later (VS Code zoom, a resize that changes the font), such an image no longer matches its cells. Too
/// small leaves cells blank; too big runs past the bottom and the terminal scrolls everything ratatui has drawn. In
/// cells, the terminal always fits the image exactly into the rectangle voxbox laid out. At worst it is rescaled
/// until the next start.
fn iterm2_in_cells(img: &RgbImage, size: Size, is_tmux: bool, erase: bool) -> Result<Protocol, String> {
    let png = terminal_png(img)?;
    let (start, esc, end) = if is_tmux { ("\x1bPtmux;", "\x1b\x1b", "\x1b\\") } else { ("", "\x1b", "") };
    let mut data = String::with_capacity(png.len() * 4 / 3 + 128);
    data.push_str(start);
    if erase {
        data.push_str(&erase_seq(esc, size));
    }
    data.push_str(&format!(
        "{esc}]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0;doNotMoveCursor=1:",
        png.len(),
        size.width,
        size.height
    ));
    data.push_str(&base64_simd::STANDARD.encode_to_string(&png));
    data.push('\x07');
    data.push_str(end);
    Ok(Protocol::ITerm2(Iterm2 { data, size, is_tmux }))
}

/// `img` as a PNG to send to the terminal: as small as reasonably quick to make, since every byte goes through the
/// terminal (and its flow control) on each redraw.
///
/// The `image` crate's own PNG setting (`write_to`) uses its fast compressor, which barely compresses noisy MRI: a
/// lightbox of 33 tiles came to 6 MB per redraw, all of it sent again after every resize. Ordinary deflate makes such
/// images about half the size; most slices are grey (the gray colour map, no coloured layers or marks), and those
/// also go as 8-bit greyscale, a third of the data: about 3× smaller in all, and quicker to encode.
pub fn terminal_png(img: &RgbImage) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut png = Vec::new();
    let enc = PngEncoder::new_with_quality(&mut png, CompressionType::Default, FilterType::Adaptive);
    let res = if img.pixels().all(|p| p.0[0] == p.0[1] && p.0[1] == p.0[2]) {
        image::GrayImage::from_fn(img.width(), img.height(), |x, y| image::Luma([img.get_pixel(x, y).0[0]]))
            .write_with_encoder(enc)
    } else {
        img.write_with_encoder(enc)
    };
    res.map_err(|e| e.to_string())?;
    Ok(png)
}

/// Drop the "erase the area" prefix ratatui-image puts before iTerm2 and sixel images.
///
/// Erasing first is right when an image lands on cells that held text. But when a slice replaces a slice of the same
/// size, terminals that decode images asynchronously (VS Code's xterm.js) show the erased, empty cells for a frame or
/// two before the new image arrives: a black flash on every step. Our images are opaque and cover their whole area,
/// so drawing straight over the previous one is enough. If the prefix isn't exactly what we expect (a different
/// ratatui-image version), the image is left untouched.
pub fn without_erase(proto: Protocol) -> Protocol {
    fn strip(data: &mut String, size: Size, is_tmux: bool) {
        let (start, esc) = if is_tmux { ("\x1bPtmux;", "\x1b\x1b") } else { ("", "\x1b") };
        let erase = format!("{start}{}", erase_seq(esc, size));
        if let Some(rest) = data.strip_prefix(&erase) {
            *data = format!("{start}{rest}");
        }
    }
    match proto {
        Protocol::ITerm2(mut p) => {
            strip(&mut p.data, p.size, p.is_tmux);
            Protocol::ITerm2(p)
        }
        Protocol::Sixel(mut p) => {
            strip(&mut p.data, p.size, p.is_tmux);
            Protocol::Sixel(p)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_asks_for_kitty_compression() {
        // without it, every kitty slice goes out as raw RGBA: several MB per step, slow through tmux
        assert!(query_options().kitty_compression);
    }

    #[test]
    fn no_images_without_a_reported_cell_size() {
        // ratatui-image falls back to half blocks with a guessed cell size; images sized from it would not fit
        assert_eq!(unanswered(&[]), Some("terminal did not answer the graphics query"));
        assert_eq!(
            unanswered(&[Capability::Sixel, Capability::CellSize(None)]),
            Some("terminal did not report its cell size in pixels")
        );
        assert_eq!(unanswered(&[Capability::Kitty, Capability::CellSize(Some((9, 18)))]), None);
    }

    #[test]
    fn terminal_pngs_are_greyscale_when_the_image_is_grey() {
        // a noisy grey image (like an MRI slice) and the same with one coloured pixel (a crosshair, a layer)
        let mut g = RgbImage::from_fn(64, 48, |x, y| {
            let v = ((x * 7919 + y * 104_729) % 251) as u8;
            Rgb([v, v, v])
        });
        let grey = terminal_png(&g).unwrap();
        let back = image::load_from_memory(&grey).unwrap();
        assert_eq!(back.color(), image::ColorType::L8);
        assert_eq!(back.to_rgb8(), g, "the same pixels");
        g.put_pixel(3, 4, Rgb([255, 0, 0]));
        let colour = terminal_png(&g).unwrap();
        let back = image::load_from_memory(&colour).unwrap();
        assert_eq!(back.color(), image::ColorType::Rgb8);
        assert_eq!(back.to_rgb8(), g);
        // and smaller than what `write_to` makes
        let mut fast = Vec::new();
        g.write_to(&mut std::io::Cursor::new(&mut fast), image::ImageFormat::Png).unwrap();
        assert!(grey.len() * 2 < fast.len(), "{} vs {}", grey.len(), fast.len());
    }

    #[test]
    fn xtversion_answers() {
        assert_eq!(parse_xtversion(b"\x1bP>|xterm.js(5.6.0)\x1b\\\x1b[0n").as_deref(), Some("xterm.js(5.6.0)"));
        assert_eq!(parse_xtversion(b"junk\x1bP>|kitty(0.39.1)\x1b\\\x1b[0n").as_deref(), Some("kitty(0.39.1)"));
        assert_eq!(parse_xtversion(b"\x1b[0n"), None);
    }

    #[test]
    fn only_placeholder_terminals_get_kitty() {
        // VS Code (xterm.js) answers the kitty query "OK" but draws placeholders as boxes
        assert!(kitty_placeholders("kitty(0.39.1)"));
        assert!(kitty_placeholders("ghostty 1.2.0"));
        assert!(!kitty_placeholders("xterm.js(5.6.0)"));
        assert!(!kitty_placeholders("WezTerm 20240203-110809-5046fc22"));
    }
}
