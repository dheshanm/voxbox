//! The window box under the layers panel: the selected image's histogram with its window marked on a colour ramp,
//! and the window's ends, centre and width as fields to nudge or type. Every part works with the keyboard (Tab to
//! it, ←→ field, ↑↓ nudge, digits type) and the mouse (drag the ends or the band, wheel to nudge, click a field).

use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::panes::num;
use super::{meta, panel_focus, theme};
use crate::app::{App, Track, WinField, WinHit};
use crate::render::cmap::{self, Window};
use crate::vol::{Histogram, Volume};

/// Rows of the whole box: border, histogram (2), ramp, fields, border.
pub const FULL: u16 = 6;
/// Rows of the compact box (fields only), when there is no room for the whole one.
pub const COMPACT: u16 = 3;

/// The box's height in `avail` rows: whole, compact, or none (0).
pub fn height(avail: u16) -> u16 {
    if avail >= FULL {
        FULL
    } else if avail >= COMPACT {
        COMPACT
    } else {
        0
    }
}

/// Split a column `r` between the layers panel (on top, as tall as its content) and the window box right under
/// it. The box gives way to the panel's stack and details, but the panel's key grid gives way to the box.
pub fn split(app: &App, v: &Volume, r: Rect) -> (Rect, Option<Rect>) {
    let tw = meta::text_width(r.width);
    let body = super::layers::body_height(app, v, tw) as u16 + 2;
    let boxh = height(r.height.saturating_sub(body));
    let ph = super::layers::height(app, v, tw, r.height - boxh);
    let panel = Rect { height: ph, ..r };
    let win = (boxh > 0).then(|| Rect { y: r.y + ph, height: boxh, ..r });
    (panel, win)
}

/// The same, for a grid cell the panel fills: the box at the bottom, the panel above it taking the rest.
pub fn split_fill(app: &App, v: &Volume, r: Rect) -> (Rect, Option<Rect>) {
    let body = super::layers::body_height(app, v, meta::text_width(r.width)) as u16 + 2;
    let boxh = height(r.height.saturating_sub(body));
    let panel = Rect { height: r.height - boxh, ..r };
    let win = (boxh > 0).then(|| Rect { y: r.y + panel.height, height: boxh, ..r });
    (panel, win)
}

/// The values a track `w` columns wide shows: the histogram's span and the window, with a margin so neither end
/// of the window sits on the border.
pub fn axis(hist: Option<&Histogram>, win: Window) -> (f32, f32) {
    let (a, b) = match hist {
        Some(h) => (h.axis.0.min(win.lo), h.axis.1.max(win.hi)),
        None => (win.lo, win.hi),
    };
    let pad = (b - a) * 0.04;
    (a - pad, b + pad)
}

/// Heights (in eighths of a cell, 0..=`2 * 8`) of the histogram's columns over `track`: square roots of the
/// counts, so the tissue shows beside a large background peak; any non-zero count gets at least an eighth.
pub fn columns(hist: &Histogram, track: &Track) -> Vec<u8> {
    let w = track.rect.width as usize;
    let (a, b) = track.axis;
    let step = (b - a) / w.max(1) as f32;
    let counts: Vec<f32> =
        (0..w).map(|c| (hist.count(a + c as f32 * step, a + (c + 1) as f32 * step) as f32).sqrt()).collect();
    let max = counts.iter().cloned().fold(0.0f32, f32::max);
    counts
        .iter()
        .map(|&c| if c > 0.0 && max > 0.0 { ((c / max * 16.0).round() as u8).clamp(1, 16) } else { 0 })
        .collect()
}

const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

pub fn draw(f: &mut Frame, app: &App, v: &Volume, r: Rect) {
    let focused = app.win_focused();
    let name = match app.selected() {
        Some(l) => l.name(),
        None => v.name(),
    };
    let mut block = panel_focus("", focused).title(Line::from(vec![
        Span::raw(" "),
        Span::styled("window", if focused { theme::key() } else { theme::bold() }),
        Span::styled(format!(" · {name} "), theme::dim()),
    ]));
    if let Some(c) = app.sel_cmap() {
        block = block.title(Line::styled(format!(" {} ", c.name()), theme::dim()).right_aligned());
    }
    if let Some(n) = &app.winbox.edit.note {
        block = block.title_bottom(Line::styled(format!(" {n} "), Style::new().fg(theme::crit())));
    }
    let inner = block.inner(r);
    f.render_widget(block, r);
    let text = inner.inner(Margin { horizontal: 1, vertical: 0 });
    let mut hit = WinHit { area: r, track: None, fields: Vec::new() };
    let Some(win) = app.sel_window() else {
        let msg = "a label map has no window (+ - in the list: opacity)";
        f.render_widget(Paragraph::new(Line::styled(msg, theme::dim())), text);
        app.pointer.hits.borrow_mut().win = Some(hit);
        return;
    };
    if text.height >= 4 && text.width >= 4 {
        let rect = Rect { height: 3, ..text };
        let hist = app.sel_histogram();
        let axis = app.win_drag_track().map_or_else(|| axis(hist.as_ref(), win), |t| t.axis);
        let track = Track { rect, axis };
        draw_track(f, app, hist.as_ref(), &track, win);
        hit.track = Some(track);
    }
    let fy = if text.height >= 4 { text.y + 3 } else { text.y };
    let frow = Rect { y: fy, height: 1, ..text };
    let (line, fields) = fields(app, win, frow, focused);
    f.render_widget(Paragraph::new(line), frow);
    hit.fields = fields;
    app.pointer.hits.borrow_mut().win = Some(hit);
}

/// The histogram (two rows) and the ramp under it: each column in the colour that value is drawn in, the window's
/// ends marked `┃`.
fn draw_track(f: &mut Frame, app: &App, hist: Option<&Histogram>, track: &Track, win: Window) {
    let r = track.rect;
    let heights = hist.map(|h| columns(h, track)).unwrap_or_else(|| vec![0; r.width as usize]);
    let cmap = app.sel_cmap().unwrap_or(crate::render::cmap::Colormap::Gray);
    // an overlay is transparent under its window (that is its threshold): shown as background
    let overlay = app.selected().is_some();
    let (lc, hc) = (track.col_of(win.lo), track.col_of(win.hi));
    let mut top = Vec::new();
    let mut bottom = Vec::new();
    let mut ramp = Vec::new();
    for (c, &h) in heights.iter().enumerate() {
        let x = r.x + c as u16;
        let v = track.value_at(x);
        let inside = v >= win.lo && v <= win.hi;
        let st = Style::new().fg(if inside { theme::accent() } else { theme::faint() });
        top.push(Span::styled(EIGHTHS[h.saturating_sub(8) as usize], st));
        bottom.push(Span::styled(EIGHTHS[h.min(8) as usize], st));
        let n = ((v - win.lo) / win.width()).clamp(0.0, 1.0);
        let handle = x == lc || x == hc;
        ramp.push(if overlay && v < win.lo && !handle {
            Span::styled("·", Style::new().fg(theme::faint()))
        } else {
            let rgb = cmap.rgb(n);
            let bg = cmap::color(n, cmap, app.display.mode);
            if handle {
                // black or white, whichever stands out on that colour
                let lum = 0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32;
                let fg = if lum > 128.0 { Color::Black } else { Color::White };
                Span::styled("┃", Style::new().fg(fg).bg(bg).add_modifier(Modifier::BOLD))
            } else {
                Span::styled(" ", Style::new().bg(bg))
            }
        });
    }
    let lines = vec![Line::from(top), Line::from(bottom), Line::from(ramp)];
    f.render_widget(Paragraph::new(lines), r);
}

/// The fields row: `lo 120  hi 870  centre 495  width 750`, the selected field bracketed when the box has the
/// focus (and a value being typed shown in it), and where each field is.
fn fields(app: &App, win: Window, r: Rect, focused: bool) -> (Line<'static>, Vec<(WinField, Rect)>) {
    let edit = &app.winbox.edit;
    let value = |fl: WinField| match (&edit.typing, focused && fl == edit.field) {
        (Some(t), true) => format!("{t}▏"),
        _ => num(fl.of(win) as f64),
    };
    let build = |short: bool| {
        WinField::ALL
            .iter()
            .map(|&fl| {
                let name = match (short, fl) {
                    (true, WinField::Center) => "c",
                    (true, WinField::Width) => "w",
                    _ => fl.name(),
                };
                (fl, name, value(fl))
            })
            .collect::<Vec<_>>()
    };
    let width = |v: &[(WinField, &str, String)]| {
        v.iter().map(|(_, n, s)| n.chars().count() + s.chars().count() + 3).sum::<usize>() + v.len() - 1
    };
    let mut items = build(false);
    if width(&items) > r.width as usize {
        items = build(true);
    }
    let mut spans = Vec::new();
    let mut hits = Vec::new();
    let mut x = r.x;
    for (i, (fl, name, val)) in items.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" "));
            x += 1;
        }
        let on = focused && fl == edit.field;
        let (open, close) = if on { ("[", "]") } else { (" ", " ") };
        let st = if on { theme::key().add_modifier(Modifier::REVERSED) } else { Style::new() };
        let seg = vec![
            Span::styled(open, theme::key()),
            Span::styled(format!("{name} "), if on { st } else { theme::dim() }),
            Span::styled(val, if on { st } else { theme::bold() }),
            Span::styled(close, theme::key()),
        ];
        let w: u16 = seg.iter().map(|s| s.width() as u16).sum();
        hits.push((fl, Rect::new(x, r.y, w, 1).intersection(r)));
        x = x.saturating_add(w);
        spans.extend(seg);
    }
    hits.retain(|h| !h.1.is_empty());
    (Line::from(spans), hits)
}
