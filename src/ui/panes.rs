//! The pane grid: picks the arrangement that shows the most image, then draws each plane.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::{panel, panel_focus, theme};
use crate::app::{App, ImageGeom, Jump};
use crate::render::Plane;
use crate::render::cmap;
use crate::render::fit::Fit;
use crate::render::gfx::{Job, place, slot};
use crate::render::glyphs;
use crate::render::halfblock::SliceView;
use crate::render::jump::{self, JumpGrid};
use crate::render::layer::Overlay;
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
            let s: usize = planes.iter().zip(rects).map(|(p, r)| score(vol, *p, *r, app.cell_aspect)).sum();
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
    if planes.len() != 3 || app.zoom.is_some() {
        return None;
    }
    let (rects, info) = grid_cells(body);
    Some(Arrangement { panes: planes.into_iter().zip(rects).collect(), info: Some(info) })
}

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, body: Rect) {
    draw_arranged(f, app, vol, &arrange(app, vol, body), true);
}

/// Draw the planes where `arr` puts them; the info cell too when `info` (the caller may put something else there).
pub fn draw_arranged(f: &mut Frame, app: &App, vol: &Volume, arr: &Arrangement, info: bool) {
    let mut jobs = Vec::new();
    let mut hits = Vec::new();
    for (p, r) in &arr.panes {
        let title = pane_title(app, vol, *p, "");
        let active = *p == app.active && !app.meta_focus;
        let drawn = draw_view(f, app, vol, *p, *r, &title, active, Show::Fit, None, slot(*p, false), true, &mut jobs);
        hits.push((*p, *r, drawn.map(|d| d.geom)));
    }
    {
        let mut h = app.hits.borrow_mut();
        h.panes = hits;
        h.zoom_main = None;
        h.zoom_thumb = None;
    }
    if let Some(g) = app.graphics() {
        g.draw(f, &jobs);
    }
    if let Some(r) = arr.info.filter(|_| info) {
        let b = panel("info");
        let i = b.inner(r);
        f.render_widget(b, r);
        f.render_widget(Paragraph::new(info_lines(app, vol)), i);
    }
}

/// "1 Axial · Superior · 81/160" plus an optional suffix.
pub fn pane_title(app: &App, vol: &Volume, p: Plane, suffix: &str) -> String {
    let a = p.normal();
    format!("{} {} · {} · {}/{}{suffix}", p.index() + 1, p.title(), p.view(), app.cursor[a] + 1, vol.canon.dims[a])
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

/// Draw one view: border and title, its slice (half blocks right away, or a protocol-image job), orientation
/// letters and, with `compass`, the diffusion gradient compass. `overview` outlines that region (thumbnail).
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
    jobs: &mut Vec<Job<'a>>,
) -> Option<Drawn> {
    let block = panel_focus(title, active);
    let i = block.inner(r);
    f.render_widget(block, r);
    if i.width == 0 || i.height == 0 {
        return None;
    }
    let (ax, ay) = p.axes();
    let (w, h, sx, sy) = (vol.canon.dims[ax], vol.canon.dims[ay], vol.canon.spacing[ax], vol.canon.spacing[ay]);
    // jump mode's grid goes on this plane's main view, which magnifies once the labels would crowd
    let jumping = app.jump.as_ref().filter(|j| j.plane == p && slot == crate::render::gfx::slot(p, false));
    let show = match jumping {
        Some(j) => jump_show(app, (w, h, sx, sy), i, show, j),
        None => show,
    };
    let jump = jumping.map(|j| j.grid);
    // image rect (cells), canvas (pixels) and pixel aspect
    let (rect, canvas, pa) = match app.graphics() {
        Some(g) => {
            // leave a one-cell margin for the orientation letters: text can't be drawn over protocol images
            let area = i.inner(Margin { horizontal: 1, vertical: 1 });
            let (fw, fh) = g.font();
            match show {
                Show::Fit => {
                    let pl = place(area, (fw, fh), w, h, sx, sy)?;
                    (pl.rect, (pl.cw as usize, pl.ch as usize), 1.0)
                }
                Show::Zoom(..) => (area, (area.width as usize * fw as usize, area.height as usize * fh as usize), 1.0),
            }
        }
        None => (i, (i.width as usize, i.height as usize * 2), app.cell_aspect / 2.0),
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
    if app.graphics().is_some() {
        jobs.push(Job {
            slot,
            plane: p,
            rect,
            canvas,
            region,
            overview,
            vol,
            cursor: app.cursor,
            t: app.t,
            window: app.window,
            cmap: app.cmap,
            radiological: app.radiological,
            crosshair: app.crosshair,
            smooth: app.smooth,
            jump,
            layers: app.layers.list(),
            layers_gen: app.layers.generation(),
            base_style: app.layers.base(),
        });
    } else {
        let s = slice::extract(vol, p, app.cursor, app.t, app.radiological);
        let crosshair = app.crosshair.then(|| p.cursor_xy(vol.canon.dims, app.cursor, app.radiological));
        let view = SliceView {
            slice: &s,
            region,
            window: app.window,
            cmap: app.cmap,
            mode: app.mode,
            smooth: app.smooth,
            crosshair,
            overview,
            overlay: (!app.layers.is_empty() || !app.layers.base().is_plain()).then_some(Overlay {
                base: vol,
                layers: app.layers.list(),
                base_style: app.layers.base(),
                plane: p,
                cursor: app.cursor,
                t: app.t,
                radiological: app.radiological,
                smooth: app.smooth,
            }),
            jump,
        };
        f.render_widget(view, rect);
        if let Some(g) = &jump {
            jump_labels(f, app, g, &geom, rect);
        }
    }
    // orientation letters just inside the pane edges (on the border, neighbouring panes' letters would touch)
    let (l, rr, t, b) = p.labels(app.radiological);
    let st = Style::new().fg(theme::LABEL).bg(Color::Reset).add_modifier(Modifier::BOLD);
    let buf = f.buffer_mut();
    let (mx, my) = (i.x + i.width / 2, i.y + i.height / 2);
    for (x, y, ch) in [(i.x, my, l), (i.right() - 1, my, rr), (mx, i.y, t), (mx, i.bottom() - 1, b)] {
        if let Some(c) = buf.cell_mut((x, y)) {
            c.set_char(ch).set_style(st);
        }
    }
    // diffusion files: the current gradient direction on the bottom edge (border text, so protocol images never
    // cover it), right-aligned, leaving the corners and a cell of border either side
    if compass {
        let room = r.width.saturating_sub(6) as usize;
        if let Some(l) = super::gradients::compass(vol, app.t, p, app.radiological, room) {
            let w = l.width() as u16;
            buf.set_line(r.right() - 2 - w, r.bottom() - 1, &l, w);
        }
    }
    Some(Drawn { geom, frame, region })
}

/// How a view shows while jump mode `j` is on it: as asked, until the labels would crowd, then magnified about the
/// pick (see `jump::view`). `i` is the pane inside its border.
fn jump_show(app: &App, (w, h, sx, sy): (usize, usize, f64, f64), i: Rect, show: Show, j: &Jump) -> Show {
    // the canvas a zoomed view gets (the whole pane, less the letters' margin with images), and a label's size on it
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
            ViewFrame { w, h, sx, sy, cw: i.width as usize, ch: i.height as usize * 2, pa: app.cell_aspect / 2.0 },
            (1.0, 2.0),
        ),
    };
    if frame.cw == 0 || frame.ch == 0 {
        return show;
    }
    let (z0, c0) = match show {
        Show::Fit => (1.0, (w as f64 / 2.0, h as f64 / 2.0)),
        Show::Zoom(z, c) => (z, c),
    };
    let grids = j.history.iter().map(|h| h.0).chain(std::iter::once(j.grid));
    let (z, c) = jump::view(&frame, z0, c0, grids, label);
    // unchanged: keep the view as it was (a fitted image keeps its own rect)
    if z == z0 && c == c0 { show } else { Show::Zoom(z, c) }
}

/// Jump mode's labels as text over a half-block image (a pixel font can't be read at two pixels per cell): one
/// cell each, at its intersection, kept inside the image `rect`.
fn jump_labels(f: &mut Frame, app: &App, g: &JumpGrid, geom: &ImageGeom, rect: Rect) {
    let st =
        Style::new().fg(Color::Black).bg(cmap::term_color(app.cmap.box_color(), app.mode)).add_modifier(Modifier::BOLD);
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
    let v = vol.canon.voxel(app.cursor);
    let w = vol.canon.world(app.cursor);
    let val = vol.at(app.cursor, app.t);
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    // canonical axis n runs towards R/A/S, i.e. along world x/y/z (nearest, if oblique); it's fed by voxel axis src[n]
    let (vi, wi) = if app.meta_focus {
        (None, None)
    } else {
        let n = app.active.normal();
        (Some(vol.canon.src[n]), Some(n))
    };
    let triple = |xs: [String; 3], hi: Option<usize>| {
        let mut out = Vec::with_capacity(5);
        for (i, x) in xs.into_iter().enumerate() {
            if i > 0 {
                out.push(Span::raw(" "));
            }
            out.push(if hi == Some(i) { Span::styled(x, theme::key()) } else { Span::raw(x) });
        }
        out
    };
    let mut spans = vec![k(" vox ")];
    spans.extend(triple(v.map(|x| x.to_string()), vi));
    spans.push(k("  mm "));
    spans.extend(triple(w.map(|x| format!("{x:.1}")), wi));
    spans.extend([k("  value "), Span::styled(num(val as f64), theme::bold())]);
    // the selected layer's value; with the base selected, the topmost visible label layer's label
    let shown = match app.selected() {
        Some(l) => Some(l),
        None => app.layers.list().iter().rev().find(|l| l.visible && l.style.is_labels()),
    };
    if let Some(l) = shown {
        let name = l.name();
        let short = name.split('.').next().unwrap_or(&name).to_string();
        let text = super::layers::value_text(app, vol, l).unwrap_or_else(|| "—".into());
        spans.extend([k(&format!("  {short} ")), Span::styled(text, theme::bold())]);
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
        orient.push(Span::styled(format!(" oblique {:.1}°", c.obliquity), Style::new().fg(theme::WARN)));
    }
    let v = c.voxel(app.cursor);
    let w = c.world(app.cursor);
    let mut lines = vec![
        Line::from(vec![k("file"), Span::styled(vol.name(), theme::bold())]),
        Line::from(vec![k("dims"), Span::raw(dims)]),
        Line::from(vec![k("voxel"), Span::raw(format!("{pix} {unit}"))]),
        Line::from(vec![k("type"), Span::raw(format!("{} · {fmt}", vol.dtype.name()))]),
        Line::from(orient),
        Line::from(""),
        Line::from(vec![k("cursor"), Span::raw(format!("{} {} {}", v[0], v[1], v[2]))]),
        Line::from(vec![k("mm"), Span::raw(format!("{:.1} {:.1} {:.1}", w[0], w[1], w[2]))]),
        Line::from(vec![k("value"), Span::styled(num(vol.at(app.cursor, app.t) as f64), theme::bold())]),
    ];
    if vol.nt > 1 {
        let tr = h.pixdim[4];
        let tu = h.time_unit();
        let when = if tr > 0.0 { format!("  ({} {tu})", num(tr * app.t as f64)) } else { String::new() };
        lines.push(Line::from(vec![k("volume"), Span::raw(format!("{} of {}{when}", app.t, vol.nt))]));
    }
    lines.push(Line::from(vec![
        k("window"),
        Span::raw(format!("{} … {}", num(app.window.lo as f64), num(app.window.hi as f64))),
    ]));
    if !h.descrip.is_empty() {
        lines.push(Line::from(vec![k("descrip"), Span::styled(h.descrip.clone(), theme::dim())]));
    }
    lines
}
