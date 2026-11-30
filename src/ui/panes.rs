//! The pane grid: picks the arrangement that shows the most image, then draws each plane.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};

use super::{panel, panel_focus, theme};
use crate::app::{App, ImageGeom};
use crate::render::Plane;
use crate::render::fit::Fit;
use crate::render::gfx::{Job, place};
use crate::render::halfblock::SliceView;
use crate::render::slice;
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
        let [top, bot] = Layout::vertical([Constraint::Ratio(1, 2); 2]).areas(body);
        let [a, b] = Layout::horizontal([Constraint::Ratio(1, 2); 2]).areas(top);
        let [c, d] = Layout::horizontal([Constraint::Ratio(1, 2); 2]).areas(bot);
        cands.push((vec![a, b, c], Some(d)));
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

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, body: Rect) {
    let arr = arrange(app, vol, body);
    let mut jobs = Vec::new();
    let mut hits = Vec::new();
    for (p, r) in &arr.panes {
        let (area, geom) = draw_pane(f, app, vol, *p, *r);
        hits.push((*p, *r, geom));
        if let Some(area) = area {
            jobs.push(Job {
                plane: *p,
                area,
                vol,
                cursor: app.cursor,
                t: app.t,
                window: app.window,
                cmap: app.cmap,
                radiological: app.radiological,
                crosshair: app.crosshair,
                smooth: app.smooth,
            });
        }
    }
    app.hits.borrow_mut().panes = hits;
    if let Some(g) = app.graphics() {
        g.draw(f, &jobs);
    }
    if let Some(r) = arr.info {
        let b = panel("info");
        let i = b.inner(r);
        f.render_widget(b, r);
        f.render_widget(Paragraph::new(info_lines(app, vol)), i);
    }
}

/// Draw a pane's frame and labels, and its half-block image. Returns the area for a protocol image (graphics mode)
/// and where the slice content sits on screen (for the mouse).
fn draw_pane(f: &mut Frame, app: &App, vol: &Volume, p: Plane, r: Rect) -> (Option<Rect>, Option<ImageGeom>) {
    let a = p.normal();
    let n = vol.canon.dims[a];
    let title = format!("{} {} · {} · {}/{}", p.index() + 1, p.title(), p.view(), app.cursor[a] + 1, n);
    let active = p == app.active && !app.meta_focus;
    let block = panel_focus(&title, active);
    let i = block.inner(r);
    f.render_widget(block, r);
    if i.width == 0 || i.height == 0 {
        return (None, None);
    }
    let (ax, ay) = p.axes();
    let (w, h, sx, sy) = (vol.canon.dims[ax], vol.canon.dims[ay], vol.canon.spacing[ax], vol.canon.spacing[ay]);
    let (image_area, geom) = if let Some(g) = app.graphics() {
        // leave a one-cell margin for the orientation letters: text can't be drawn over protocol images
        let area = i.inner(Margin { horizontal: 1, vertical: 1 });
        let (fw, fh) = g.font();
        let geom = place(area, (fw, fh), w, h, sx, sy).map(|pl| ImageGeom {
            x0: pl.rect.x as f64 + pl.ox as f64 / fw as f64,
            y0: pl.rect.y as f64 + pl.oy as f64 / fh as f64,
            w: pl.dw as f64 / fw as f64,
            h: pl.dh as f64 / fh as f64,
            sw: w,
            sh: h,
        });
        (Some(area), geom)
    } else {
        let s = slice::extract(vol, p, app.cursor, app.t, app.radiological);
        let fit = Fit::new(s.w, s.h, s.sx, s.sy, i.width, i.height, app.cell_aspect);
        let crosshair = app.crosshair.then(|| p.cursor_xy(vol.canon.dims, app.cursor, app.radiological));
        let view = SliceView { slice: &s, fit, window: app.window, cmap: app.cmap, mode: app.mode, crosshair };
        f.render_widget(view, i);
        let geom = (fit.dw > 0).then(|| ImageGeom {
            x0: (i.x as usize + fit.ox) as f64,
            y0: i.y as f64 + fit.oy as f64 / 2.0,
            w: fit.dw as f64,
            h: fit.dh as f64 / 2.0,
            sw: w,
            sh: h,
        });
        (None, geom)
    };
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
    (image_area, geom)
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

/// Value, voxel and world coordinates at the cursor.
pub fn cursor_spans(app: &App, vol: &Volume) -> Vec<Span<'static>> {
    let v = vol.canon.voxel(app.cursor);
    let w = vol.canon.world(app.cursor);
    let val = vol.at(app.cursor, app.t);
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    vec![
        k(" vox "),
        Span::raw(format!("{} {} {}", v[0], v[1], v[2])),
        k("  mm "),
        Span::raw(format!("{:.1} {:.1} {:.1}", w[0], w[1], w[2])),
        k("  value "),
        Span::styled(num(val as f64), theme::bold()),
    ]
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
        0 => "Analyze 7.5".to_string(),
        v => format!("NIfTI-{v}{}", if h.is_pair() { " pair" } else { "" }),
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
        lines.push(Line::from(vec![k("volume"), Span::raw(format!("{}/{}{when}", app.t + 1, vol.nt))]));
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
