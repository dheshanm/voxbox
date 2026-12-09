//! The time-series plot under the image (4D files): the voxel under the cursor across all volumes, with the
//! current volume marked. Drawn as Braille text, so it looks the same with images or half blocks.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Axis, Chart, Dataset, GraphType};

use super::keys;
use super::panes::num;
use super::{panel, theme};
use crate::app::{App, Series, TsHit};
use crate::vol::{SeriesStats, Volume, series_stats};

/// Rows for the plot under an image area of `h` rows.
pub fn height(h: u16) -> u16 {
    (h / 4).clamp(6, 10)
}

/// Plot y range with 5% padding (±1 around a flat series).
fn y_bounds(lo: f64, hi: f64) -> (f64, f64) {
    if hi > lo {
        let pad = (hi - lo) * 0.05;
        (lo - pad, hi + pad)
    } else {
        (lo - 1.0, hi + 1.0)
    }
}

/// The cell column of the marker for volume `t` in a graph area, the same way the chart's Braille canvas places it
/// (x bounds −0.5 … nt − 0.5, two dots per cell).
pub fn marker_col(graph: Rect, t: usize, nt: usize) -> u16 {
    let dots = graph.width as f64 * 2.0;
    let px = ((t as f64 + 0.5) * (dots - 1.0) / nt.max(1) as f64).round();
    graph.x + ((px / 2.0) as u16).min(graph.width.saturating_sub(1))
}

/// The label on the current-volume marker: number, time (with a known TR), the value there and, for diffusion
/// files, the volume's b-value and direction.
pub fn marker_label(vol: &Volume, t: usize, value: Option<f32>) -> String {
    label_with(vol, t, value, super::gradients::volume_label(vol, t))
}

/// The marker label with `extra` (the diffusion part, if any) after the value.
fn label_with(vol: &Volume, t: usize, value: Option<f32>, extra: Option<String>) -> String {
    let mut s = format!(" vol {t}");
    if let Some(tr) = vol.tr_seconds() {
        s += &format!(" · {} s", num(tr * t as f64));
    }
    match value {
        Some(v) if v.is_finite() => s += &format!(" · {}", num(v as f64)),
        Some(v) => s += &format!(" · {v}"),
        None => {}
    }
    if let Some(g) = extra {
        s += &format!(" · {g}");
    }
    s.push(' ');
    s
}

/// Where the label goes on the graph's top row: right of the marker, else left of it; None if it fits neither side.
fn label_x(graph: Rect, col: u16, len: u16) -> Option<u16> {
    if col + 1 + len <= graph.right() {
        Some(col + 1)
    } else if col >= graph.x + len {
        Some(col - len)
    } else {
        None
    }
}

/// The top title: the image (when layers are open, so it is clear which one is plotted), the voxel and its
/// statistics.
pub fn title(app: &App, s: &Series, stats: Option<&SeriesStats>) -> Line<'static> {
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    let sep = || k(" · ");
    let mut spans = vec![Span::styled(" time series", theme::heading())];
    if !app.stack.layers.is_empty() {
        spans.extend([sep(), Span::styled(s.vol.name(), theme::bold())]);
    }
    let Some(c) = s.voxel else {
        spans.extend([sep(), k("cursor outside this image"), Span::raw(" ")]);
        return Line::from(spans);
    };
    let v = s.vol.canon.voxel(c);
    spans.extend([sep(), k("vox "), Span::raw(format!("{} {} {}", v[0], v[1], v[2]))]);
    match stats {
        Some(s) => {
            spans.extend([sep(), k("mean "), Span::raw(num(s.mean)), sep(), k("sd "), Span::raw(num(s.sd))]);
            spans.extend([sep(), k("tSNR "), Span::styled(s.tsnr().map_or("–".into(), num), theme::bold())]);
        }
        None => spans.extend([sep(), k("no finite values")]),
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

/// Draw the plot of `s` (the selected 4D layer, or the base) in `r`.
pub fn draw(f: &mut Frame, app: &App, s: &Series, r: Rect) {
    let (vol, cur) = (s.vol, s.t);
    let series = s.voxel.map_or_else(Vec::new, |c| vol.series(c));
    let stats = series_stats(&series);
    let points: Vec<(f64, f64)> =
        series.iter().enumerate().filter(|(_, v)| v.is_finite()).map(|(t, v)| (t as f64, *v as f64)).collect();
    let (lo, hi) = stats.as_ref().map_or((0.0, 1.0), |s| (s.min, s.max));
    let (ylo, yhi) = y_bounds(lo, hi);

    let nt = vol.nt;
    let mut bottom = vec![Span::styled(format!(" vol 0 … {}", nt - 1), theme::dim())];
    if let Some(tr) = vol.tr_seconds() {
        bottom.push(Span::styled(format!(" · TR {} s ({} s)", num(tr), num(tr * nt as f64)), theme::dim()));
    }
    bottom.push(Span::styled(format!(" · {} … {} ", num(lo), num(hi)), theme::dim()));
    let block = panel("").title(title(app, s, stats.as_ref())).title_bottom(Line::from(bottom));
    let graph = block.inner(r);

    let t = cur as f64;
    let marker = [(t, ylo), (t, yhi)];
    let here: Vec<(f64, f64)> = series.get(cur).filter(|v| v.is_finite()).map(|v| (t, *v as f64)).into_iter().collect();
    let datasets = vec![
        Dataset::default()
            .marker(Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::new().fg(theme::accent()))
            .data(&marker),
        Dataset::default().marker(Marker::Braille).graph_type(GraphType::Line).data(&points),
        Dataset::default()
            .marker(Marker::Dot)
            .graph_type(GraphType::Scatter)
            // neutral bright, as the gradients strip's current-volume tick (orange would say "not plainly the data")
            .style(Style::new().fg(theme::CURRENT).add_modifier(Modifier::BOLD))
            .data(&here),
    ];
    // no axis labels: the graph fills the inner area, so a column maps straight to a volume (see `TsHit`)
    let chart = Chart::new(datasets)
        .block(block)
        .x_axis(Axis::default().bounds([-0.5, nt as f64 - 0.5]))
        .y_axis(Axis::default().bounds([ylo, yhi]));
    f.render_widget(chart, r);
    controls(f, app, r);
    // the current volume, written next to the top of its marker
    if graph.width > 0 && graph.height > 0 {
        let value = series.get(cur).copied();
        let col = marker_col(graph, cur, nt);
        // the diffusion part makes the label long: on a narrow plot drop the direction, then the b-value, rather
        // than the whole label
        let extras = [super::gradients::volume_label(vol, cur), super::gradients::b_label(vol, cur), None];
        let fits = extras.into_iter().find_map(|e| {
            let label = label_with(vol, cur, value, e);
            label_x(graph, col, label.chars().count() as u16).map(|x| (x, label))
        });
        if let Some((x, label)) = fits {
            let st = Style::new().fg(theme::accent()).add_modifier(Modifier::BOLD);
            let buf = f.buffer_mut();
            buf.set_string(x, graph.y, &label, st);
            // the b-value in its shell's colour, as the gradients strip's bars and legend show it
            let b = super::gradients::b_label(vol, cur).map(|b| format!(" {b}"));
            if let (Some(b), Some(c)) = (b, super::gradients::volume_color(vol, cur))
                && let Some(i) = label.find(&b)
            {
                let start = x + label[..i].chars().count() as u16 + 1;
                for col in start..(start + b.chars().count() as u16 - 1).min(graph.right()) {
                    buf[(col, graph.y)].set_fg(c);
                }
            }
        }
    }
    app.pointer.hits.borrow_mut().ts = Some(TsHit { panel: r, graph, nt });
}

/// The play button and `t hide`, right-aligned on the plot's bottom border (over whatever else is there, as a
/// right-aligned title would be): `Space ▶ play`, or `Space ‖ ▶ 5/s` while playing (`◀` backward). Both are
/// buttons.
fn controls(f: &mut Frame, app: &App, r: Rect) {
    if r.width < 4 || r.height < 2 {
        return;
    }
    let arrow = super::play_arrow(app.playback.fps);
    let play = match app.playback.run {
        Some(_) => format!(" ‖ {arrow} {}", super::fps_label(app.playback.fps)),
        None => format!(" {arrow} play"),
    };
    let (space, t) = (keys::single("Space"), keys::single("t"));
    let parts: [(String, Style, Option<_>); 6] = [
        (" ".into(), theme::dim(), None),
        ("Space".into(), theme::key(), space),
        (play, Style::new().fg(theme::accent()), space),
        (" · ".into(), theme::dim(), None),
        ("t".into(), theme::key(), t),
        (" hide ".into(), theme::dim(), t),
    ];
    let w: u16 = parts.iter().map(|(s, ..)| Span::raw(s.as_str()).width() as u16).sum();
    // inside the corners; dropped when the plot is too narrow for it
    let Some(mut x) = r.right().checked_sub(1 + w).filter(|&x| x > r.x) else { return };
    let y = r.bottom() - 1;
    let x0 = x;
    let mut hits = app.pointer.hits.borrow_mut();
    let spans: Vec<Span> =
        parts.into_iter().map(|(s, st, k)| keys::label(s, st, k, &mut x, y, &mut hits.keys)).collect();
    f.buffer_mut().set_line(x0, y, &Line::from(spans), w);
}
