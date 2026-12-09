//! The lightbox view (`m`): evenly spaced slices of the active plane in a grid, as many as the screen holds at a
//! useful size, each with its slice number under it. The cursor's slice is highlighted (and has the crosshair).

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph};

use super::panes::{Img, Show, draw_image, letters, low_res_note, num};
use super::theme;
use crate::app::App;
use crate::render::Plane;
use crate::render::gfx::LIGHTBOX_SLOT;
use crate::render::lightbox::{self, MIN_TILE_COLS};
use crate::vol::Volume;

/// Columns between tiles.
const GAP: u16 = 1;
/// Rows under each tile for its slice number.
const LABEL: u16 = 1;

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, body: Rect, p: Plane) {
    let n = p.normal();
    let dims = vol.canon.dims;
    let (lo, hi) = lightbox::range(vol, p, app.lb_extent(vol), false);
    let inner = Block::bordered().inner(body);
    // a tile image's height per cell of width: the slice's in mm, over the cells' own shape
    let cell_hw = match app.graphics() {
        Some(g) => {
            let (fw, fh) = g.font();
            f64::from(fh) / f64::from(fw.max(1))
        }
        None => app.display.cell_aspect,
    };
    let aspect = crate::snapshot::mm_aspect(vol, p) / cell_hw.max(0.1);
    let cols = app.layout.lightbox.and_then(|l| l.cols);
    let g = lightbox::fit((inner.width, inner.height), aspect, LABEL, GAP, MIN_TILE_COLS, cols, hi - lo + 1);
    let slices = lightbox::spread(lo, hi, g.n);
    let cur = app.nav.cursor[n];

    let every = if slices.len() > 1 { (hi - lo) as f64 / (slices.len() - 1) as f64 } else { 0.0 };
    let mut title = format!("{} {} · lightbox · {}/{} · ", p.index() + 1, p.title(), cur + 1, dims[n]);
    title += &if slices.len() > hi - lo {
        format!("all {} slices ({}–{})", slices.len(), lo + 1, hi + 1)
    } else {
        format!(
            "{} of {} slices ({}–{}) · every {}",
            slices.len(),
            hi - lo + 1,
            lo + 1,
            hi + 1,
            num((every * 10.0).round() / 10.0)
        )
    };
    let active = !app.panels.meta_focus;
    f.render_widget(super::panel_focus_line(super::panes::view_title(app, p, &title, active), active), body);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    // the orientation letters, once, on the border (every tile is the same way round); the top one only clear of
    // the title
    let top = f.buffer_mut()[(body.x + body.width / 2, body.y)].clone();
    letters(f, app, p, body);
    if body.width / 2 < title.chars().count() as u16 + 4 {
        f.buffer_mut()[(body.x + body.width / 2, body.y)] = top;
    }

    // the grid, centred
    let (tw, th) = (g.tile_w, g.img_h);
    let used_w = g.cols * tw + (g.cols - 1) * GAP;
    let used_h = g.rows * (th + LABEL);
    let x0 = inner.x + inner.width.saturating_sub(used_w) / 2;
    let y0 = inner.y + inner.height.saturating_sub(used_h) / 2;
    let (ax, ay) = p.axes();
    let mut jobs = Vec::new();
    let mut tiles = Vec::with_capacity(slices.len());
    for (i, &sl) in slices.iter().enumerate() {
        let (c, r) = ((i % g.cols as usize) as u16, (i / g.cols as usize) as u16);
        let (x, y) = (x0 + c * (tw + GAP), y0 + r * (th + LABEL));
        let img_r = Rect::new(x, y, tw, th).intersection(inner);
        let on = sl == cur;
        let mut pos = app.nav.cursor;
        pos[n] = sl;
        if !on {
            // without a crosshair only the slice matters: a cursor move elsewhere need not redraw this tile
            pos[ax] = 0;
            pos[ay] = 0;
        }
        let img = Img {
            pos,
            crosshair: on && app.display.crosshair,
            letters: false,
            show: Show::Fit,
            overview: None,
            slot: LIGHTBOX_SLOT + i,
            solo: None,
        };
        if let Some(d) = draw_image(f, app, vol, p, img_r, img, None, &mut jobs) {
            tiles.push((sl, img_r, d.geom));
        }
        let label_r = Rect::new(x, y + th, tw, LABEL).intersection(inner);
        if !label_r.is_empty() {
            let st = if on { theme::key().add_modifier(Modifier::BOLD | Modifier::REVERSED) } else { theme::dim() };
            let text = if on { format!(" {} ", sl + 1) } else { (sl + 1).to_string() };
            f.render_widget(Paragraph::new(Line::styled(text, st)).centered(), label_r);
        }
    }
    // some tiles in half blocks (no terminal images, or a menu over them): say so on the bottom edge
    if jobs.len() < tiles.len() {
        let room = body.width.saturating_sub(4) as usize;
        if let Some(l) = low_res_note(app.graphics().is_some(), room) {
            f.buffer_mut().set_line(body.x + 2, body.bottom() - 1, &l, l.width() as u16);
        }
    }
    {
        let mut h = app.pointer.hits.borrow_mut();
        h.panes = vec![(p, body, None)];
        h.shown.clear();
        h.zoom_main = None;
        h.zoom_thumb = None;
        h.jump_mag = None;
        h.tiles = tiles;
        h.lb_cols = g.cols;
        h.lb_max_cols = lightbox::max_cols(inner.width, GAP, hi - lo + 1);
    }
    if let Some(gx) = app.graphics() {
        // not under an open menu's box
        super::menu::uncover(app, f.area(), &mut jobs);
        gx.draw(f, &jobs);
    }
}
