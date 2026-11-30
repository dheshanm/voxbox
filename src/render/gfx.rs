//! Full-resolution slices through a terminal graphics protocol (kitty, sixel, iTerm2) via ratatui-image.
//!
//! Each pane's slice is resampled to the exact pixel size of the cells it occupies, with physical (mm) proportions
//! and the crosshair drawn at native resolution. It is then encoded once and cached until the pane's content
//! changes; panes that changed are encoded in parallel.

use std::cell::RefCell;

use image::{DynamicImage, Rgb, RgbImage};
use ratatui::Frame;
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::{Capability, Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

use super::Plane;
use super::cmap::Window;
use super::resample::resample;
use super::slice::{self, Slice};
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

/// Query the terminal (must run before the input thread starts reading stdin) and decide on a protocol.
pub fn detect(choice: Choice) -> (Option<Gfx>, Detection) {
    let none = |note: Option<String>| (None, Detection { protocol: None, font: (0, 0), tmux: false, note });
    if choice == Choice::Off {
        return none(None);
    }
    let mut picker = match Picker::from_query_stdio() {
        Ok(p) => p,
        Err(e) => return none(Some(format!("terminal query failed: {e}"))),
    };
    let fs = picker.font_size();
    let caps = picker.capabilities().clone();
    let vscode = std::env::var("TERM_PROGRAM").is_ok_and(|t| t == "vscode");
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
            p => Some(p),
        },
    };
    if fs.width == 0 || fs.height == 0 {
        return none(Some("terminal did not report its cell size in pixels".into()));
    }
    let det = Detection { protocol: proto, font: (fs.width, fs.height), tmux: picker.tmux_detected(), note };
    match proto {
        Some(p) => {
            picker.set_protocol_type(p);
            (Some(Gfx::new(picker)), det)
        }
        None => (None, det),
    }
}

/// Everything that determines a pane's pixels; the cache key.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    rect: Rect,
    cursor: [usize; 3],
    t: usize,
    window: (u32, u32),
    radiological: bool,
    crosshair: bool,
    smooth: bool,
}

struct Cached {
    key: Key,
    proto: Option<Protocol>,
}

pub struct Gfx {
    picker: Picker,
    cache: RefCell<[Option<Cached>; 3]>,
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

pub const CROSSHAIR: [u8; 3] = [64, 210, 120];

/// Draw a slice into an RGB canvas: resampled, windowed to gray, crosshair at `cursor` (slice voxel coordinates).
pub fn paint(
    s: &Slice,
    p: &Placement,
    window: Window,
    smooth: bool,
    cursor: Option<(usize, usize)>,
    font_w: u16,
) -> RgbImage {
    let mut img = RgbImage::new(p.cw, p.ch);
    let v = resample(&s.px, s.w, s.h, p.dw as usize, p.dh as usize, smooth);
    for y in 0..p.dh {
        for x in 0..p.dw {
            let g = window.norm(v[(y * p.dw + x) as usize]).map_or(0, |n| (n * 255.0).round() as u8);
            img.put_pixel(p.ox + x, p.oy + y, Rgb([g, g, g]));
        }
    }
    if let Some((cx, cy)) = cursor {
        let (kx, ky) = (p.dw as f64 / s.w as f64, p.dh as f64 / s.h as f64);
        let px = ((cx as f64 + 0.5) * kx) as i64;
        let py = ((cy as f64 + 0.5) * ky) as i64;
        let th = (font_w as i64 / 8).max(1); // ~1 px at 1×, 2 px on HiDPI
        // keep the cursor voxel itself visible
        let gap_x = (kx / 2.0).ceil() as i64 + 2 * th;
        let gap_y = (ky / 2.0).ceil() as i64 + 2 * th;
        let half = th / 2;
        let col = Rgb(CROSSHAIR);
        for y in 0..p.dh as i64 {
            if (y - py).abs() > gap_y {
                for d in 0..th {
                    let x = px - half + d;
                    if (0..p.dw as i64).contains(&x) {
                        img.put_pixel(p.ox + x as u32, p.oy + y as u32, col);
                    }
                }
            }
        }
        for x in 0..p.dw as i64 {
            if (x - px).abs() > gap_x {
                for d in 0..th {
                    let y = py - half + d;
                    if (0..p.dh as i64).contains(&y) {
                        img.put_pixel(p.ox + x as u32, p.oy + y as u32, col);
                    }
                }
            }
        }
    }
    img
}

/// One pane to draw: plane, image area (cells) and display state.
pub struct Job<'a> {
    pub plane: Plane,
    pub area: Rect,
    pub vol: &'a Volume,
    pub cursor: [usize; 3],
    pub t: usize,
    pub window: Window,
    pub radiological: bool,
    pub crosshair: bool,
    pub smooth: bool,
}

impl Gfx {
    pub fn new(picker: Picker) -> Self {
        Gfx { picker, cache: RefCell::new([None, None, None]) }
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
        *self.cache.borrow_mut() = [None, None, None];
    }

    fn key(j: &Job) -> Key {
        Key {
            rect: j.area,
            cursor: j.cursor,
            t: j.t,
            window: (j.window.lo.to_bits(), j.window.hi.to_bits()),
            radiological: j.radiological,
            crosshair: j.crosshair,
            smooth: j.smooth,
        }
    }

    fn encode(picker: &Picker, j: &Job) -> Option<Protocol> {
        let fs = picker.font_size();
        let s = slice::extract(j.vol, j.plane, j.cursor, j.t, j.radiological);
        let p = place(j.area, (fs.width, fs.height), s.w, s.h, s.sx, s.sy)?;
        let cur = j.crosshair.then(|| j.plane.cursor_xy(j.vol.canon.dims, j.cursor, j.radiological));
        let img = paint(&s, &p, j.window, j.smooth, cur, fs.width);
        let size = Size::new(p.rect.width, p.rect.height);
        match picker.new_protocol(DynamicImage::ImageRgb8(img), size, Resize::Fit(None)) {
            Ok(proto) => Some(proto),
            Err(e) => {
                tracing::warn!("image encoding failed: {e}");
                None
            }
        }
    }

    /// Encode the panes whose content changed (in parallel), then draw every pane's image.
    pub fn draw(&self, f: &mut Frame, jobs: &[Job]) {
        let stale: Vec<&Job> = {
            let cache = self.cache.borrow();
            jobs.iter().filter(|j| cache[j.plane.index()].as_ref().is_none_or(|c| c.key != Self::key(j))).collect()
        };
        if !stale.is_empty() {
            let picker = &self.picker;
            let encoded: Vec<(usize, Key, Option<Protocol>)> = std::thread::scope(|sc| {
                let hs: Vec<_> = stale
                    .iter()
                    .map(|j| sc.spawn(move || (j.plane.index(), Self::key(j), Self::encode(picker, j))))
                    .collect();
                hs.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            let mut cache = self.cache.borrow_mut();
            for (i, key, proto) in encoded {
                cache[i] = Some(Cached { key, proto });
            }
        }
        let cache = self.cache.borrow();
        for j in jobs {
            let Some(Cached { proto: Some(proto), .. }) = &cache[j.plane.index()] else { continue };
            let s = proto.size();
            let Some(p) = place_rect(j, s) else { continue };
            f.render_widget(Image::new(proto), p);
        }
    }
}

/// The cell rectangle a cached image of `size` cells occupies inside the job's area (centred).
fn place_rect(j: &Job, size: Size) -> Option<Rect> {
    let a = j.area;
    if size.width > a.width || size.height > a.height {
        return None;
    }
    Some(Rect::new(a.x + (a.width - size.width) / 2, a.y + (a.height - size.height) / 2, size.width, size.height))
}
