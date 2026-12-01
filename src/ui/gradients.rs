//! The gradients strip under the time-series plot (diffusion files with a `.bval` / `.bvec`): a b-value bar and a
//! direction colour for every volume, on the plot's x axis, with the current volume highlighted.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::panes::num;
use super::{panel, theme, timeseries};
use crate::app::{App, TsHit};
use crate::render::Plane;
use crate::render::cmap::term_color;
use crate::vol::Volume;
use crate::vol::gradients::Gradients;

/// Rows of b-value bars.
const BAR_ROWS: u16 = 2;
/// Bar glyphs, by eighths of a cell.
const BARS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// Rows inside the strip: the b-value bars, a row of directions, or one line for a table that could not be read.
fn rows(g: &Gradients) -> u16 {
    let n = if g.has_bvals() { BAR_ROWS } else { 0 } + u16::from(g.bvecs.is_some());
    n.max(1)
}

/// Rows for the strip (border included); 0 without a gradient table.
pub fn height(vol: &Volume) -> u16 {
    vol.gradients.as_ref().map_or(0, |g| rows(g) + 2)
}

/// Colour of shell `i` of the table (b0 is dim).
pub fn shell_color(g: &Gradients, i: usize) -> Color {
    match g.shells.get(i) {
        Some((0, _)) | None => theme::DIM,
        Some(_) => {
            let weighted = i - usize::from(g.shells.first().is_some_and(|s| s.0 == 0));
            theme::SHELLS[weighted % theme::SHELLS.len()]
        }
    }
}

/// Volume `t` for the time-series marker label: `b=2000 g=(0.43 0.87 -0.22)`. None without a table.
pub fn volume_label(vol: &Volume, t: usize) -> Option<String> {
    let g = vol.gradients.as_ref()?;
    let b = b_label(vol, t);
    let dir = g
        .bvecs
        .as_ref()
        .and_then(|v| v.get(t))
        .filter(|_| !g.has_bvals() || !g.is_b0(t))
        .map(|v| format!("g=({:.2} {:.2} {:.2})", v[0], v[1], v[2]));
    let parts: Vec<String> = b.into_iter().chain(dir).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The b-value part of `volume_label` alone: `b=2000`.
pub fn b_label(vol: &Volume, t: usize) -> Option<String> {
    vol.gradients.as_ref()?.bvals.get(t).map(|b| format!("b={}", num(*b)))
}

/// The top title: the shells, each in its colour (the legend for the bars).
fn title(g: &Gradients) -> Line<'static> {
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    let mut spans = vec![Span::styled(" gradients", Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD))];
    if g.has_bvals() {
        let n = g.shells.len();
        spans.extend([k(" · "), Span::raw(format!("{n} shell{}", if n == 1 { "" } else { "s" }))]);
        for (i, (b, count)) in g.shells.iter().enumerate() {
            let name = if *b == 0 { "b0".to_string() } else { b.to_string() };
            spans.extend([k(" · "), Span::styled(name, Style::new().fg(shell_color(g, i))), k(&format!("×{count}"))]);
        }
    } else if g.bvecs.is_some() {
        spans.extend([k(" · "), k("directions only")]);
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

/// The bottom title: the files read (by extension: they are named after the image), and what went wrong with the
/// others.
fn sources(g: &Gradients) -> Line<'static> {
    let exts: Vec<String> =
        g.sources.iter().filter_map(|p| p.extension()).map(|e| format!(".{}", e.to_string_lossy())).collect();
    let mut spans = Vec::new();
    if !exts.is_empty() {
        spans.push(Span::styled(format!(" {} ", exts.join(" + ")), theme::dim()));
    }
    for e in &g.errors {
        spans.push(Span::styled(format!(" {e} "), Style::new().fg(theme::CRIT)));
    }
    Line::from(spans)
}

/// The key to the strip's rows, for the bottom edge: what the bars are and which axis each direction colour means
/// (the pure colours, then examples of the mixes that directions between two axes get).
fn legend(g: &Gradients, mode: crate::render::cmap::ColorMode) -> Vec<Span<'static>> {
    let k = |s: &str| Span::styled(s.to_string(), theme::dim());
    let mut spans = Vec::new();
    if g.has_bvals() {
        spans.extend([k("· bars "), Span::raw("b-value"), k(" ")]);
    }
    if g.bvecs.is_some() {
        spans.extend([k("· colour "), Span::raw("direction")]);
        for (rgb, axis) in [([255, 0, 0], "L–R"), ([0, 255, 0], "A–P"), ([0, 0, 255], "S–I")] {
            spans.extend([Span::styled(" █ ", Style::new().fg(term_color(rgb, mode))), k(axis)]);
        }
        spans.push(Span::raw(" "));
        for rgb in [[255, 255, 0], [255, 0, 255], [0, 255, 255]] {
            spans.push(Span::styled("█", Style::new().fg(term_color(rgb, mode))));
        }
        spans.extend([k(" in between (mixed) · "), Span::styled("·", theme::dim()), k(" b0 ")]);
    }
    spans
}

/// Below this in-plane fraction (more than ~70° out of the plane) a direction counts as through the plane.
pub const THROUGH_PLANE: f64 = 0.35;

/// The on-screen axis of an in-plane direction (`dx` right, `dy` up): `─ ╱ │ ╲`, each covering 45° around its own
/// angle, or `⊙` when the direction is mostly through the plane. An axis, not an arrow: the signal is the same for
/// g and −g.
pub fn axis_glyph(dx: f64, dy: f64) -> char {
    if dx.hypot(dy) < THROUGH_PLANE {
        return '⊙';
    }
    match dy.atan2(dx).to_degrees().rem_euclid(180.0) {
        d if !(22.5..157.5).contains(&d) => '─',
        d if d < 67.5 => '╱',
        d if d < 112.5 => '│',
        _ => '╲',
    }
}

/// Volume `t`'s direction in pane `p`'s on-screen axes: (right, up) components of the unit vector. None for b0
/// volumes and without directions.
pub fn in_plane(vol: &Volume, t: usize, p: Plane, radiological: bool) -> Option<(f64, f64)> {
    let g = vol.gradient_canon(t)?;
    let (ax, ay) = p.axes();
    let dx = if p.mirror_x(radiological) { -g[ax] } else { g[ax] };
    Some((dx, g[ay]))
}

/// The compass glyph's colour: direction colour `rgb` taken a third of the way to white.
pub fn glyph_rgb(rgb: [u8; 3]) -> [u8; 3] {
    rgb.map(|c| c + ((255 - c) as f64 / 3.0).round() as u8)
}

/// The gradient compass for pane `p`'s bottom edge: ` g ╲ 71% ` (the direction's axis on screen and how much of it
/// lies in the plane), ` g ╲ ` if that is wider than `width`; None if neither fits or there is no direction.
pub fn compass(
    vol: &Volume,
    t: usize,
    p: Plane,
    radiological: bool,
    mode: crate::render::cmap::ColorMode,
    width: usize,
) -> Option<Line<'static>> {
    let (dx, dy) = in_plane(vol, t, p, radiological)?;
    // the strip's direction colour, lightened: a one-cell-thin line in pure blue is hard to see on a dark background
    let rgb = glyph_rgb(vol.direction_rgb(t)?);
    let glyph = Span::styled(
        axis_glyph(dx, dy).to_string(),
        Style::new().fg(term_color(rgb, mode)).add_modifier(Modifier::BOLD),
    );
    // explicit colours throughout: unstyled text would take the border's
    let pct = Span::styled(format!(" {:.0}% ", dx.hypot(dy).min(1.0) * 100.0), Style::new().fg(Color::Reset));
    let full = Line::from(vec![Span::styled(" g ", theme::dim()), glyph.clone(), pct]);
    let short =
        Line::from(vec![Span::styled(" g ", theme::dim()), glyph, Span::styled(" ", Style::new().fg(Color::Reset))]);
    [full, short].into_iter().find(|l| l.width() <= width)
}

/// The b-value bar of one volume: its glyph in each bar row, top first.
fn bar(b: f64, bmax: f64, b0: bool) -> [char; BAR_ROWS as usize] {
    let full = BAR_ROWS as usize * 8;
    let level = if bmax > 0.0 { ((b / bmax) * full as f64).round() as usize } else { 0 };
    // every volume shows at least a sliver, and a weighted one more than a b0 (b = 200 of 3000 would round to the
    // same sliver)
    let level = level.clamp(if b0 { 1 } else { 2 }, full);
    std::array::from_fn(|row| {
        let below = (BAR_ROWS as usize - 1 - row) * 8;
        BARS[level.saturating_sub(below).min(8)]
    })
}

pub fn draw(f: &mut Frame, app: &App, vol: &Volume, r: Rect) {
    let Some(g) = &vol.gradients else { return };
    let nt = vol.nt;
    let mut left = sources(g);
    // the current volume, with its direction colour next to the numbers it comes from
    let here = volume_label(vol, app.t).map(|l| {
        let mut spans = vec![Span::styled(format!(" vol {} · {l} ", app.t), theme::bold())];
        if let Some(rgb) = vol.direction_rgb(app.t).filter(|_| g.bvecs.is_some()) {
            spans.push(Span::styled("█ ", Style::new().fg(term_color(rgb, app.mode))));
        }
        Line::from(spans)
    });
    // the key to the rows, when the bottom edge has room for it beside the files and the current volume
    let key = legend(g, app.mode);
    let used = left.width() + here.as_ref().map_or(0, Line::width) + 2;
    if used + key.iter().map(Span::width).sum::<usize>() < r.width as usize {
        left.spans.extend(key);
    }
    let mut block = panel("").title(title(g)).title_bottom(left);
    if let Some(h) = here {
        block = block.title_bottom(h.right_aligned());
    }
    let graph = block.inner(r);
    f.render_widget(block, r);
    if graph.width == 0 || graph.height == 0 {
        return;
    }
    let hit = TsHit { panel: r, graph, nt };
    app.hits.borrow_mut().grad = Some(hit);
    if !g.has_bvals() && g.bvecs.is_none() {
        let st = Style::new().fg(theme::CRIT);
        f.buffer_mut().set_stringn(graph.x + 1, graph.y, "gradient table not usable", graph.width as usize - 1, st);
        return;
    }
    // the same columns as the plot above: the marker column shows the current volume
    let marker = timeseries::marker_col(graph, app.t, nt);
    let bmax = g.bmax();
    let buf = f.buffer_mut();
    for col in graph.x..graph.right() {
        let here = col == marker;
        let t = if here { app.t } else { hit.volume_at(col) };
        let bg = if here { Style::new().bg(theme::FAINT) } else { Style::new() };
        let mut y = graph.y;
        if let Some(b) = g.bvals.get(t) {
            let color = if here { theme::WARN } else { shell_color(g, g.shell[t]) };
            for ch in bar(*b, bmax, g.is_b0(t)) {
                if y < graph.bottom() {
                    buf[(col, y)].set_char(ch).set_style(bg.fg(color));
                }
                y += 1;
            }
        }
        if g.bvecs.is_some() && y < graph.bottom() {
            match vol.direction_rgb(t) {
                Some(rgb) => buf[(col, y)].set_char('█').set_style(bg.fg(term_color(rgb, app.mode))),
                None => buf[(col, y)].set_char('·').set_style(bg.fg(theme::DIM)),
            };
        }
    }
}
