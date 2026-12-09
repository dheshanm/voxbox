//! The pane grid: picks the arrangement that shows the most image, then draws each plane.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::{panel, theme};
use crate::app::{App, ImageGeom, Jump};
use crate::render::Plane;
use crate::render::cmap;
use crate::render::fit::Fit;
use crate::render::gfx::{JUMP_SLOT, Job, Solo, overlay, place, slot};
use crate::render::glyphs;
use crate::render::halfblock::SliceView;
use crate::render::jump::{self, JumpGrid, JumpMark};
use crate::render::slice;
use crate::render::view::{Frame as ViewFrame, Region};
use crate::vol::Volume;

/// Where each shown plane goes, plus an info cell when the arrangement has a spare one.
pub struct Arrangement {
    pub panes: Vec<(Plane, Rect)>,
    pub info: Option<Rect>,
}

fn inner(r: Rect) -> Rect {
    Block::bordered().inner(r)
}

/// Displayed pixels for a plane in a rect (for comparing arrangements).
fn score(vol: &Volume, p: Plane, r: Rect, cell_aspect: f64) -> usize {
    let (ax, ay) = p.axes();
    let c = &vol.canon;
    let i = inner(r);
    Fit::new(c.dims[ax], c.dims[ay], c.spacing[ax], c.spacing[ay], i.width, i.height, cell_aspect).area()
}

/// Displayed pixels of every pane of an arrangement (more is better).
pub fn score_of(app: &App, vol: &Volume, arr: &Arrangement) -> usize {
    arr.panes.iter().map(|(p, r)| score(vol, *p, *r, app.display.cell_aspect)).sum()
}

pub fn arrange(app: &App, vol: &Volume, body: Rect) -> Arrangement {
    let planes = app.shown();
    let n = planes.len() as u32;
    if n <= 1 {
        return Arrangement { panes: planes.into_iter().map(|p| (p, body)).collect(), info: None };
    }
    let row = Layout::horizontal(vec![Constraint::Ratio(1, n); n as usize]).split(body).to_vec();
    let col = Layout::vertical(vec![Constraint::Ratio(1, n); n as usize]).split(body).to_vec();
    let mut cands: Vec<(Vec<Rect>, Option<Rect>)> = vec![(row, None), (col, None)];
    if n == 3 {
        let (rects, info) = grid_cells(body);
        cands.push((rects.to_vec(), Some(info)));
    }
    // most image wins; ties keep the earlier (row, then column, then grid)
    let best = cands
        .into_iter()
        .enumerate()
        .max_by_key(|(i, (rects, _))| {
            let s: usize = planes.iter().zip(rects).map(|(p, r)| score(vol, *p, *r, app.display.cell_aspect)).sum();
            (s, usize::MAX - i)
        })
        .map(|(_, c)| c)
        .unwrap();
    Arrangement { panes: planes.into_iter().zip(best.0).collect(), info: best.1 }
}

/// Three panes in a 2×2 grid, the fourth cell spare.
fn grid_cells(body: Rect) -> ([Rect; 3], Rect) {
    let [top, bot] = Layout::vertical([Constraint::Ratio(1, 2); 2]).areas(body);
    let [a, b] = Layout::horizontal([Constraint::Ratio(1, 2); 2]).areas(top);
    let [c, d] = Layout::horizontal([Constraint::Ratio(1, 2); 2]).areas(bot);
    ([a, b, c], d)
}

/// The 2×2 grid arrangement whatever it scores; None unless exactly three planes are shown (or zoomed).
pub fn grid(app: &App, body: Rect) -> Option<Arrangement> {
    let planes = app.shown();
    if planes.len() != 3 || app.layout.zoom.is_some() {
        return None;
    }
    let (rects, info) = grid_cells(body);
    Some(Arrangement { panes: planes.into_iter().zip(rects).collect(), info: Some(info) })
}

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, body: Rect) {
    draw_arranged(f, app, vol, &arrange(app, vol, body), true);
}

/// Draw the planes where `arr` puts them; the info cell too when `info` (the caller may put something else there).
///
/// In jump mode the magnifier takes the place of the panes (and info cell) beside the jump plane's pane, which keeps
/// its view and shows only the grid's outline. With no room beside it, that pane shows the labels itself.
pub fn draw_arranged(f: &mut Frame, app: &App, vol: &Volume, arr: &Arrangement, info: bool) {
    let mut jobs = Vec::new();
    let mut hits = Vec::new();
    let mut shown = Vec::new();
    let jumping =
        app.modes.jump.as_ref().and_then(|j| arr.panes.iter().find(|(p, _)| *p == j.plane).map(|(_, r)| (j, *r)));
    let area = arr.panes.iter().map(|(_, r)| *r).chain(arr.info).reduce(|a, b| a.union(b));
    let mag = jumping.zip(area).and_then(|((_, r), area)| magnifier_rect(area, r));
    let covered = |r: Rect| mag.is_some_and(|m| m.intersects(r));
    for (p, r) in arr.panes.iter().filter(|(_, r)| !covered(*r)) {
        let title = pane_title(app, vol, *p, "");
        let active = *p == app.nav.active && !app.panels.meta_focus;
        let jump = jumping
            .filter(|(j, _)| j.plane == *p)
            .map(|(j, _)| (j, if mag.is_some() { Role::Outline } else { Role::Labels }));
        let drawn =
            draw_view(f, app, vol, *p, *r, &title, active, Show::Fit, None, slot(*p, false), true, jump, &mut jobs);
        hits.push((*p, *r, drawn.map(|d| d.geom)));
        shown.extend(drawn.map(|d| (*p, d.frame, d.region)));
    }
    let mag_hit = match (mag, jumping) {
        (Some(m), Some((j, _))) => draw_magnifier(f, app, vol, j, m, &mut jobs).map(|g| (m, g)),
        _ => None,
    };
    {
        let mut h = app.pointer.hits.borrow_mut();
        h.panes = hits;
        h.shown = shown;
        h.zoom_main = None;
        h.zoom_thumb = None;
        h.jump_mag = mag_hit;
    }
    if let Some(g) = app.graphics() {
        // not under an open menu's box
        super::menu::uncover(app, f.area(), &mut jobs);
        g.draw(f, &jobs);
    }
    if let Some(r) = arr.info.filter(|r| info && !covered(*r)) {
        let b = panel("info");
        let i = b.inner(r);
        f.render_widget(b, r);
        f.render_widget(Paragraph::new(info_lines(app, vol)), i);
    }
}

/// "1 Axial · Superior · 81/160" plus an optional suffix.
pub fn pane_title(app: &App, vol: &Volume, p: Plane, suffix: &str) -> String {
    let a = p.normal();
    format!("{} {} · {} · {}/{}{suffix}", p.index() + 1, p.title(), p.view(), app.nav.cursor[a] + 1, vol.canon.dims[a])
}

/// What a view shows: the whole slice, or a zoomed region (factor, centre in display slice coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Show {
    Fit,
    Zoom(f64, (f64, f64)),
}

/// Where a drawn view's slice sits and how it maps (for the mouse and the zoom maths).
#[derive(Debug, Clone, Copy)]
pub struct Drawn {
    pub geom: ImageGeom,
    pub frame: ViewFrame,
    pub region: Region,
}

/// How a view shows jump mode's grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    /// Lines and labels, magnifying in place once the labels would crowd.
    Labels,
    /// Lines and labels on a view already framed for them (the magnifier).
    Magnifier,
    /// Only the outline: the pane beside the magnifier, which keeps its view.
    Outline,
}

/// Draw one view: border and title, its slice (half blocks right away, or a protocol-image job), orientation
/// letters and, with `compass`, the diffusion gradient compass. `overview` outlines that region (thumbnail).
/// `jump`: jump mode's grid, and how this view shows it.
#[allow(clippy::too_many_arguments)]
pub fn draw_view<'a>(
    f: &mut Frame,
    app: &'a App,
    vol: &'a Volume,
    p: Plane,
    r: Rect,
    title: &str,
    active: bool,
    show: Show,
    overview: Option<Region>,
    slot: usize,
    compass: bool,
    jump: Option<(&Jump, Role)>,
    jobs: &mut Vec<Job<'a>>,
) -> Option<Drawn> {
    let block = super::panel_focus_line(view_title(app, p, title, active), active);
    let i = block.inner(r);
    f.render_widget(block, r);
    if i.width == 0 || i.height == 0 {
        return None;
    }
    let img =
        Img { pos: app.nav.cursor, crosshair: app.display.crosshair, letters: true, show, overview, slot, solo: None };
    let drawn = draw_image(f, app, vol, p, i, img, jump, jobs)?;
    let gfx = view_gfx(f, app, i).is_some();
    letters(f, app, p, i);
    // diffusion files: the current gradient direction on the bottom edge (border text, so protocol images never
    // cover it), right-aligned, leaving the corners and a cell of border either side
    let buf = f.buffer_mut();
    let mut used = 0;
    // the direction of what the plots show (`App::series_src`): the selected 4D layer, else the base
    if compass && let Some(s) = app.series_src() {
        let room = r.width.saturating_sub(6) as usize;
        if let Some(mut l) = super::gradients::compass(s.vol, s.t, p, app.display.radiological, room) {
            // plane colours: the glyph in the colour of the axis the direction mostly runs along
            if let (true, Some(n), Some(g)) =
                (app.display.plane_colors, super::gradients::dominant_axis(s.vol, s.t), l.spans.get_mut(1))
            {
                g.style = g.style.fg(theme::axis(n, app.display.mode));
            }
            let w = l.width() as u16;
            buf.set_line(r.right() - 2 - w, r.bottom() - 1, &l, w);
            used = w + 1;
        }
    }
    // half blocks: say so on the bottom edge, left-aligned (the compass is on the right), so a coarse picture is
    // not mistaken for the data
    if !gfx {
        let room = r.width.saturating_sub(4 + used) as usize;
        if let Some(l) = low_res_note(app.graphics().is_some(), room) {
            buf.set_line(r.x + 2, r.bottom() - 1, &l, l.width() as u16);
        }
    }
    Some(drawn)
}

/// A view's title: with plane colours, its pane number and plane name (` 1 Axial`, how pane titles start) in the
/// plane's colour, the colour of the crosshair lines that stand for this plane in the other panes; the rest in the
/// title style.
pub fn view_title<'a>(app: &App, p: Plane, title: &'a str, active: bool) -> Line<'a> {
    let st = super::title_style(active);
    let head = format!("{} {}", p.index() + 1, p.title());
    match title.strip_prefix(head.as_str()) {
        Some(rest) if app.display.plane_colors => Line::from(vec![
            Span::styled(" ", st),
            Span::styled(head, Style::new().fg(theme::axis(p.normal(), app.display.mode)).add_modifier(Modifier::BOLD)),
            Span::styled(format!("{rest} "), st),
        ]),
        _ if title.is_empty() => Line::default(),
        _ => Line::styled(format!(" {title} "), st),
    }
}

/// The orientation letters of plane `p` just inside the edges of `i` (on a border, neighbouring panes' letters would
/// touch). With plane colours, each in its axis's colour: L R along x, A P along y, S I along z.
pub fn letters(f: &mut Frame, app: &App, p: Plane, i: Rect) {
    let (l, rr, t, b) = p.labels(app.display.radiological);
    let (ax, ay) = p.axes();
    let st = |axis: usize| {
        let fg = if app.display.plane_colors { theme::axis(axis, app.display.mode) } else { theme::label_fg() };
        Style::new().fg(fg).bg(Color::Reset).add_modifier(Modifier::BOLD)
    };
    let buf = f.buffer_mut();
    let (mx, my) = (i.x + i.width / 2, i.y + i.height / 2);
    for (x, y, ch, axis) in [
        (i.x, my, l, ax),
        (i.right().saturating_sub(1), my, rr, ax),
        (mx, i.y, t, ay),
        (mx, i.bottom().saturating_sub(1), b, ay),
    ] {
        if let Some(c) = buf.cell_mut((x, y)) {
            c.set_char(ch).set_style(st(axis));
        }
    }
}

/// The terminal images a view at `r` is drawn with, if any: terminal images are drawn over the text, so a view an
/// open menu overlaps shows half blocks until it closes (canvas images let the menu show through: `Gfx::hides_text`).
pub fn view_gfx<'a>(f: &Frame, app: &'a App, r: Rect) -> Option<&'a crate::render::gfx::Gfx> {
    app.graphics()
        .filter(|g| !g.hides_text() || !super::menu::drop_rect(app, f.area()).is_some_and(|d| d.intersects(r)))
}

/// What [`draw_image`] draws.
#[derive(Debug, Clone, Copy)]
pub struct Img {
    /// The canonical position the slice goes through (its normal coordinate picks the slice; the others place the
    /// crosshair).
    pub pos: [usize; 3],
    pub crosshair: bool,
    /// Leave a cell all round for the orientation letters (terminal images only: text can't go over them).
    pub letters: bool,
    pub show: Show,
    /// Outline this region (the overview thumbnail).
    pub overview: Option<Region>,
    /// The terminal image's cache slot.
    pub slot: usize,
    /// One image of the stack alone (the layer strip), instead of all of it.
    pub solo: Option<Solo>,
}

/// Draw a slice into `i`: half blocks right away, or a protocol-image job, fitted or zoomed as `img.show` says.
/// `jump`: jump mode's grid, and how this view shows it.
#[allow(clippy::too_many_arguments)]
pub fn draw_image<'a>(
    f: &mut Frame,
    app: &'a App,
    vol: &'a Volume,
    p: Plane,
    i: Rect,
    img: Img,
    jump: Option<(&Jump, Role)>,
    jobs: &mut Vec<Job<'a>>,
) -> Option<Drawn> {
    if i.width == 0 || i.height == 0 {
        return None;
    }
    let (ax, ay) = p.axes();
    let (w, h, sx, sy) = (vol.canon.dims[ax], vol.canon.dims[ay], vol.canon.spacing[ax], vol.canon.spacing[ay]);
    let show = match jump {
        Some((j, Role::Labels)) => jump_show(app, (w, h, sx, sy), i, img.show, j),
        _ => img.show,
    };
    let jump = jump.map(|(j, role)| JumpMark { grid: j.grid, labels: role != Role::Outline });
    let gfx = view_gfx(f, app, i);
    // image rect (cells), canvas (pixels) and pixel aspect
    let (rect, canvas, pa) = match gfx {
        Some(g) => {
            let area = if img.letters { i.inner(Margin { horizontal: 1, vertical: 1 }) } else { i };
            let (fw, fh) = g.font();
            match show {
                Show::Fit => {
                    let pl = place(area, (fw, fh), w, h, sx, sy)?;
                    (pl.rect, (pl.cw as usize, pl.ch as usize), 1.0)
                }
                Show::Zoom(..) => (area, (area.width as usize * fw as usize, area.height as usize * fh as usize), 1.0),
            }
        }
        None => (i, (i.width as usize, i.height as usize * 2), app.display.cell_aspect / 2.0),
    };
    if rect.width == 0 || rect.height == 0 {
        return None;
    }
    let frame = ViewFrame { w, h, sx, sy, cw: canvas.0, ch: canvas.1, pa };
    let region = match show {
        Show::Fit => frame.fit(),
        Show::Zoom(z, c) => frame.region(z, c),
    };
    let geom = ImageGeom {
        x0: rect.x as f64 + (-region.x0) / region.width() * rect.width as f64,
        y0: rect.y as f64 + (-region.y0) / region.height() * rect.height as f64,
        w: w as f64 / region.width() * rect.width as f64,
        h: h as f64 / region.height() * rect.height as f64,
        sw: w,
        sh: h,
    };
    if gfx.is_some() {
        jobs.push(Job {
            slot: img.slot,
            plane: p,
            rect,
            canvas,
            region,
            overview: img.overview,
            vol,
            cursor: img.pos,
            t: app.nav.t,
            window: app.display.window,
            cmap: app.display.cmap,
            radiological: app.display.radiological,
            crosshair: img.crosshair,
            plane_colors: app.display.plane_colors,
            smooth: app.display.smooth,
            jump,
            layers: app.stack.layers.list(),
            layers_gen: app.stack.layers.generation(),
            base_style: app.stack.layers.base(),
            solo: img.solo,
        });
    } else {
        let s = slice::extract(vol, p, img.pos, app.nav.t, app.display.radiological);
        let crosshair = img.crosshair.then(|| p.cursor_xy(vol.canon.dims, img.pos, app.display.radiological));
        let view = SliceView {
            slice: &s,
            region,
            window: app.display.window,
            cmap: app.display.cmap,
            mode: app.display.mode,
            smooth: app.display.smooth,
            crosshair,
            cross_colors: app.display.cmap.cross_colors(p, app.display.plane_colors),
            overview: img.overview,
            overlay: overlay(
                vol,
                app.stack.layers.list(),
                app.stack.layers.base(),
                img.solo,
                p,
                img.pos,
                app.nav.t,
                app.display.radiological,
                app.display.smooth,
            ),
            jump,
        };
        f.render_widget(view, rect);
        if let Some(m) = jump.filter(|m| m.labels) {
            jump_labels(f, app, &m.grid, &geom, rect);
        }
    }
    Some(Drawn { geom, frame, region })
}

/// The bottom-edge note of a view drawn in half blocks: only while a menu covers it (`menu`: the terminal shows
/// images otherwise), or always (the terminal has no image support, or `g` turned it off). The longest that fits
/// `width`; None if none does.
pub fn low_res_note(menu: bool, width: usize) -> Option<Line<'static>> {
    let texts: &[&str] =
        if menu { &[" low res while menu is open ", " low res "] } else { &[" half-blocks · low res ", " low res "] };
    texts
        .iter()
        .find(|t| t.chars().count() <= width)
        .map(|t| Line::styled(t.to_string(), Style::new().fg(theme::warn())))
}

/// The frame a zoomed view gets inside `i` (a pane inside its border: the whole of it, less the letters' margin
/// with images), and a label's size on its canvas; None when there is no room.
fn jump_frame(app: &App, (w, h, sx, sy): (usize, usize, f64, f64), i: Rect) -> Option<(ViewFrame, (f64, f64))> {
    let (frame, label) = match app.graphics() {
        Some(gx) => {
            let area = i.inner(Margin { horizontal: 1, vertical: 1 });
            let (fw, fh) = gx.font();
            let (cw, ch) = (area.width as usize * fw as usize, area.height as usize * fh as usize);
            let (lw, lh) = glyphs::label_px(fw);
            (ViewFrame { w, h, sx, sy, cw, ch, pa: 1.0 }, (lw as f64, lh as f64))
        }
        // a text cell: one canvas pixel wide, two high
        None => (
            ViewFrame {
                w,
                h,
                sx,
                sy,
                cw: i.width as usize,
                ch: i.height as usize * 2,
                pa: app.display.cell_aspect / 2.0,
            },
            (1.0, 2.0),
        ),
    };
    (frame.cw > 0 && frame.ch > 0).then_some((frame, label))
}

/// How a view shows while jump mode `j` is on it: as asked, until the labels would crowd, then magnified about the
/// pick (see `jump::view`). `i` is the pane inside its border.
fn jump_show(app: &App, dims: (usize, usize, f64, f64), i: Rect, show: Show, j: &Jump) -> Show {
    let Some((frame, label)) = jump_frame(app, dims, i) else { return show };
    let (w, h) = (dims.0, dims.1);
    let (z0, c0) = match show {
        Show::Fit => (1.0, (w as f64 / 2.0, h as f64 / 2.0)),
        Show::Zoom(z, c) => (z, c),
    };
    let grids = j.history.iter().map(|h| h.0).chain(std::iter::once(j.grid));
    let (z, c) = jump::view(&frame, z0, c0, grids, label);
    // unchanged: keep the view as it was (a fitted image keeps its own rect)
    if z == z0 && c == c0 { show } else { Show::Zoom(z, c) }
}

/// Smallest magnifier (cells, border included): room for a useful grid.
pub const MAG_MIN: (u16, u16) = (24, 10);

/// Where jump mode's magnifier goes, beside the jump plane's `pane` within `area`: the largest part of `area` beside `pane` (left of, right of, above or below it, preferred in that order when as
/// large), if at least [`MAG_MIN`].
pub fn magnifier_rect(area: Rect, pane: Rect) -> Option<Rect> {
    let (l, r) = (pane.x.max(area.x), pane.right().min(area.right()));
    let (t, b) = (pane.y.max(area.y), pane.bottom().min(area.bottom()));
    [
        Rect { width: l.saturating_sub(area.x), ..area },
        Rect { x: r, width: area.right().saturating_sub(r), ..area },
        Rect { height: t.saturating_sub(area.y), ..area },
        Rect { y: b, height: area.bottom().saturating_sub(b), ..area },
    ]
    .into_iter()
    .filter(|s| s.width >= MAG_MIN.0 && s.height >= MAG_MIN.1)
    // the largest; of equals, the first (left, right, above, below)
    .min_by_key(|s| std::cmp::Reverse(s.area()))
}

/// Draw jump mode's magnifier into `r`: the jump plane, starting framed on the first grid (see `jump::framing`),
/// then magnifying as its labels need (`jump::view`), titled with how far it is magnified. Its image geometry, for
/// the mouse.
pub fn draw_magnifier<'a>(
    f: &mut Frame,
    app: &'a App,
    vol: &'a Volume,
    j: &Jump,
    r: Rect,
    jobs: &mut Vec<Job<'a>>,
) -> Option<ImageGeom> {
    let (ax, ay) = j.plane.axes();
    let c = &vol.canon;
    let dims = (c.dims[ax], c.dims[ay], c.spacing[ax], c.spacing[ay]);
    let first = j.history.first().map_or(j.grid, |h| h.0);
    let start = match jump_frame(app, dims, inner(r)) {
        Some((frame, _)) => {
            let (z, c) = jump::framing(&frame, &first);
            if z > 1.0 { Show::Zoom(z, c) } else { Show::Fit }
        }
        None => Show::Fit,
    };
    let show = jump_show(app, dims, inner(r), start, j);
    let z = match show {
        Show::Fit => 1.0,
        Show::Zoom(z, _) => z,
    };
    let title = format!("jump · ×{}", super::zoom::zoom_label(z));
    let jump = Some((j, Role::Magnifier));
    draw_view(f, app, vol, j.plane, r, &title, true, show, None, JUMP_SLOT, false, jump, jobs).map(|d| d.geom)
}

/// Jump mode's labels as text over a half-block image (a pixel font can't be read at two pixels per cell): one
/// cell each, at its intersection, kept inside the image `rect`.
fn jump_labels(f: &mut Frame, app: &App, g: &JumpGrid, geom: &ImageGeom, rect: Rect) {
    let st = Style::new()
        .fg(Color::Black)
        .bg(cmap::term_color(app.display.cmap.box_color(), app.display.mode))
        .add_modifier(Modifier::BOLD);
    let buf = f.buffer_mut();
    for (c, (x, y)) in g.points() {
        let col = (geom.x0 + x / geom.sw as f64 * geom.w).floor();
        let row = (geom.y0 + y / geom.sh as f64 * geom.h).floor();
        let col = (col.max(rect.x as f64) as u16).min(rect.right().saturating_sub(1));
        let row = (row.max(rect.y as f64) as u16).min(rect.bottom().saturating_sub(1));
        if let Some(cell) = buf.cell_mut((col, row)) {
            cell.set_char(c).set_style(st);
        }
    }
}

pub fn num(v: f64) -> String {
    if !v.is_finite() {
        return format!("{v}");
    }
    let a = v.abs();
    if a != 0.0 && !(1e-3..1e5).contains(&a) {
        format!("{v:.3e}")
    } else if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        let s = if a >= 100.0 { format!("{v:.1}") } else { format!("{v:.3}") };
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Value, voxel and world coordinates at the cursor. The coordinate that ↑↓ steps (the active plane's normal) is
/// drawn in the active pane's accent colour, so it's clear which number scrolling changes.
pub fn cursor_spans(app: &App, vol: &Volume) -> Vec<Span<'static>> {
    let v = vol.canon.voxel(app.nav.cursor);
    let w = vol.canon.world(app.nav.cursor);
    let val = vol.at(app.nav.cursor, app.nav.t);
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    // canonical axis n runs towards R/A/S, i.e. along world x/y/z (nearest, if oblique); it's fed by voxel axis src[n]
    let (vi, wi) = if app.panels.meta_focus {
        (None, None)
    } else {
        let n = app.nav.active.normal();
        (Some(vol.canon.src[n]), Some(n))
    };
    // with plane colours, each number in the colour of the axis it runs along (the file's voxel axis i runs along
    // the canonical axis n with src[n] = i); the one ↑↓ steps bold and underlined (in the accent without them)
    let triple = |xs: [String; 3], axes: [usize; 3], hi: Option<usize>| {
        let mut out = Vec::with_capacity(5);
        for (i, x) in xs.into_iter().enumerate() {
            if i > 0 {
                out.push(Span::raw(" "));
            }
            let st = match (app.display.plane_colors, hi == Some(i)) {
                (true, on) => {
                    let st = Style::new().fg(theme::axis(axes[i], app.display.mode));
                    if on { st.add_modifier(Modifier::BOLD | Modifier::UNDERLINED) } else { st }
                }
                (false, true) => theme::key(),
                (false, false) => Style::new(),
            };
            out.push(Span::styled(x, st));
        }
        out
    };
    let mut vox_axes = [0; 3];
    for (n, &i) in vol.canon.src.iter().enumerate() {
        vox_axes[i] = n;
    }
    let mut spans = vec![k(" vox ")];
    spans.extend(triple(v.map(|x| x.to_string()), vox_axes, vi));
    spans.push(k("  mm "));
    spans.extend(triple(w.map(|x| format!("{x:.1}")), [0, 1, 2], wi));
    spans.extend([k("  value "), Span::styled(num(val as f64), theme::bold())]);
    // the selected layer's value; with the base selected, the topmost visible label layer's label
    let shown = match app.selected() {
        Some(l) => Some(l),
        None => app.stack.layers.list().iter().rev().find(|l| l.visible && l.style.is_labels()),
    };
    if let Some(l) = shown {
        let name = l.name();
        let short = name.split('.').next().unwrap_or(&name).to_string();
        let text = super::layers::value_text(app, vol, l).unwrap_or_else(|| "—".into());
        spans.push(k(&format!("  {short} ")));
        spans.extend(super::layers::value_swatch(app, vol, l));
        spans.push(Span::styled(text, theme::bold()));
    }
    spans
}

pub fn info_lines(app: &App, vol: &Volume) -> Vec<Line<'static>> {
    let c = &vol.canon;
    let h = &vol.hdr;
    let sh = h.shape();
    let k = |s: &str| Span::styled(format!("{s:<9}"), theme::dim());
    let dims = sh[..h.ndim()].iter().map(|d| d.to_string()).collect::<Vec<_>>().join("×");
    let unit = h.space_unit();
    let pix = (1..=3).map(|i| num(h.pixdim[i])).collect::<Vec<_>>().join("×");
    let fmt = match h.version {
        v if v > 0 && !h.mgh => format!("NIfTI-{v}{}", if h.is_pair() { " pair" } else { "" }),
        _ => h.format_name(),
    };
    let mut orient = vec![k("orient"), Span::raw(format!("{} ({})", c.code(), c.source.name()))];
    if c.oblique {
        orient.push(Span::styled(format!(" oblique {:.1}°", c.obliquity), Style::new().fg(theme::warn())));
    }
    let v = c.voxel(app.nav.cursor);
    let w = c.world(app.nav.cursor);
    let mut lines = vec![
        Line::from(vec![k("file"), Span::styled(vol.name(), theme::bold())]),
        Line::from(vec![k("dims"), Span::raw(dims)]),
        Line::from(vec![k("voxel"), Span::raw(format!("{pix} {unit}"))]),
        Line::from(vec![k("type"), Span::raw(format!("{} · {fmt}", vol.dtype.name()))]),
        Line::from(orient),
        Line::from(""),
        Line::from(vec![k("cursor"), Span::raw(format!("{} {} {}", v[0], v[1], v[2]))]),
        Line::from(vec![k("mm"), Span::raw(format!("{:.1} {:.1} {:.1}", w[0], w[1], w[2]))]),
        Line::from(vec![k("value"), Span::styled(num(vol.at(app.nav.cursor, app.nav.t) as f64), theme::bold())]),
    ];
    if vol.nt > 1 {
        let tr = h.pixdim[4];
        let tu = h.time_unit();
        let when = if tr > 0.0 { format!("  ({} {tu})", num(tr * app.nav.t as f64)) } else { String::new() };
        lines.push(Line::from(vec![k("volume"), Span::raw(format!("{} of {}{when}", app.nav.t, vol.nt))]));
    }
    lines.push(Line::from(vec![
        k("window"),
        Span::raw(format!("{} … {}", num(app.display.window.lo as f64), num(app.display.window.hi as f64))),
    ]));
    if !h.descrip.is_empty() {
        lines.push(Line::from(vec![k("descrip"), Span::styled(h.descrip.clone(), theme::dim())]));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_magnifier_takes_the_largest_strip_beside_the_pane_if_big_enough() {
        let area = Rect::new(0, 0, 160, 60);
        // three panes in a row, the middle one jumping: the two sides are as wide; the earlier (left) wins a tie
        assert_eq!(magnifier_rect(area, Rect::new(53, 0, 54, 60)), Some(Rect::new(0, 0, 53, 60)));
        // the left pane jumping: everything right of it
        assert_eq!(magnifier_rect(area, Rect::new(0, 0, 53, 60)), Some(Rect::new(53, 0, 107, 60)));
        // a 2×2 grid, top-left jumping: the right column and the bottom row are as big; right wins (earlier)
        assert_eq!(magnifier_rect(area, Rect::new(0, 0, 80, 30)), Some(Rect::new(80, 0, 80, 60)));
        // bottom-right of a tall stack: above it
        assert_eq!(magnifier_rect(area, Rect::new(0, 40, 160, 20)), Some(Rect::new(0, 0, 160, 40)));
        // the pane fills the area, or what's left is too small
        assert_eq!(magnifier_rect(area, area), None);
        assert_eq!(magnifier_rect(area, Rect::new(0, 0, 140, 60)), None);
        assert_eq!(magnifier_rect(area, Rect::new(0, 0, 160, 52)), None);
    }
}
